using System;
using System.IO;
using System.Net.WebSockets;
using System.Runtime.InteropServices;
using System.Text;
using System.Threading;

// Helpers for TestComposedSidebars.ps1. No global cursor movement or keyboard input.
public static class ComposedSidebars
{
    [StructLayout(LayoutKind.Sequential)] struct Point { public int X, Y; }
    [StructLayout(LayoutKind.Sequential)] struct Rect { public int Left, Top, Right, Bottom; }
    [StructLayout(LayoutKind.Sequential)] struct Input { public uint Size, Time; }
    [StructLayout(LayoutKind.Explicit, Size = 72)]
    struct DisplayPath
    {
        [FieldOffset(0)] public long Adapter;
        [FieldOffset(8)] public uint Source;
        [FieldOffset(36)] public uint Technology;
    }
    [StructLayout(LayoutKind.Explicit, Size = 64)] struct DisplayMode { }
    [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode, Pack = 4)]
    struct SourceName
    {
        public uint Type, Size;
        public long Adapter;
        public uint Source;
        [MarshalAs(UnmanagedType.ByValTStr, SizeConst = 32)] public string Name;
    }

    [DllImport("user32.dll")] static extern int GetDisplayConfigBufferSizes(uint flags, out uint paths, out uint modes);
    [DllImport("user32.dll")] static extern int QueryDisplayConfig(uint flags, ref uint paths,
        [Out] DisplayPath[] entries, ref uint modes, [Out] DisplayMode[] values, IntPtr topology);
    [DllImport("user32.dll")] static extern int DisplayConfigGetDeviceInfo(ref SourceName request);
    [DllImport("user32.dll")] static extern bool GetLastInputInfo(ref Input input);
    [DllImport("kernel32.dll")] static extern uint GetTickCount();
    [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr w, out uint pid);
    [DllImport("user32.dll")] static extern IntPtr WindowFromPoint(Point p);
    [DllImport("user32.dll")] static extern bool ScreenToClient(IntPtr w, ref Point p);
    [DllImport("user32.dll")] static extern bool PostMessageW(IntPtr w, uint msg, IntPtr wp, IntPtr lp);
    [DllImport("user32.dll")] static extern int GetWindowLongW(IntPtr w, int index);
    [DllImport("user32.dll")] static extern IntPtr GetWindow(IntPtr w, uint command);
    [DllImport("user32.dll")] static extern bool IsWindowVisible(IntPtr w);
    [DllImport("user32.dll")] static extern bool GetWindowRect(IntPtr w, out Rect rect);
    [DllImport("user32.dll")] static extern int GetWindowRgnBox(IntPtr w, out Rect rect);
    [DllImport("user32.dll")] static extern bool SetWindowPos(IntPtr w, IntPtr after, int x, int y, int width, int height, uint flags);

    // Exclude clones as well as external displays. Recheck if topology changes during a run.
    public static string InternalDisplay()
    {
        const uint active = 2;
        if (GetDisplayConfigBufferSizes(active, out uint count, out uint modes) != 0)
            throw new InvalidOperationException("No display topology");
        var paths = new DisplayPath[count];
        if (QueryDisplayConfig(active, ref count, paths, ref modes, new DisplayMode[modes], IntPtr.Zero) != 0)
            throw new InvalidOperationException("Display topology changed");
        for (int i = 0; i < count; i++)
        {
            var p = paths[i];
            if (p.Technology != 6 && p.Technology != 11 && p.Technology != 13 && p.Technology != 0x80000000) continue;
            for (int j = 0; j < count; j++)
                if (j != i && p.Adapter == paths[j].Adapter && p.Source == paths[j].Source)
                    throw new InvalidOperationException("The internal display is mirrored");
            var request = new SourceName { Type = 1, Size = (uint)Marshal.SizeOf<SourceName>(), Adapter = p.Adapter, Source = p.Source };
            if (DisplayConfigGetDeviceInfo(ref request) == 0 && !String.IsNullOrWhiteSpace(request.Name))
                return request.Name;
        }
        throw new InvalidOperationException("No active independent internal display");
    }

    public static uint IdleMilliseconds()
    {
        var input = new Input { Size = 8 };
        if (!GetLastInputInfo(ref input)) throw new InvalidOperationException("Windows input state unavailable");
        return unchecked(GetTickCount() - input.Time);
    }

    public static void SelectCard(IntPtr rail, uint pid, int x, int y)
    {
        var p = new Point { X = x, Y = y };
        GetWindowThreadProcessId(rail, out uint owner);
        if (owner != pid || WindowFromPoint(p) != rail || !ScreenToClient(rail, ref p))
            throw new InvalidOperationException("The requested sidebar slot is covered or has moved");
        var packed = (IntPtr)((p.X & 65535) | (p.Y << 16));
        if (!PostMessageW(rail, 0x201, (IntPtr)1, packed) || !PostMessageW(rail, 0x202, IntPtr.Zero, packed))
            throw new InvalidOperationException("Failed to post the card selection to the test host");
    }

    public static bool PageReady(IntPtr popup, IntPtr rail)
    {
        // The alpha-zero WebView2 warm-up window is visible according to IsWindowVisible.
        return popup != IntPtr.Zero && IsWindowVisible(popup) && GetWindow(popup, 4) == rail
            && (GetWindowLongW(popup, -20) & 0x80020) == 0;
    }

    public static int[] ClipBounds(IntPtr rail)
    {
        if (!GetWindowRect(rail, out var r) || GetWindowRgnBox(rail, out var clip) < 2)
            throw new InvalidOperationException("No visible sidebar shape");
        return new[] { r.Left + clip.Left, r.Top + clip.Top, Math.Min(r.Right, r.Left + clip.Right),
                        Math.Min(r.Bottom, r.Top + clip.Bottom) };
    }

    public static void BackWithMatte(IntPtr matte, IntPtr rail)
    {
        // Keep both product windows in their real Z order. Only the test backing moves.
        if (!IsWindowVisible(rail) || !SetWindowPos(matte, rail, 0, 0, 0, 0, 0x253))
            throw new InvalidOperationException("Could not position the test backing");
    }

    // Loopback endpoint of this run's new WebView2 user-data directory only.
    // Runtime.evaluate is used for state and navigation. Pixels come from DWM.
    public sealed class Page : IDisposable
    {
        readonly ClientWebSocket socket = new ClientWebSocket();

        public Page(string address, int port)
        {
            var url = new Uri(address);
            if (!url.IsLoopback || url.Scheme != "ws" || url.Port != port ||
                !url.AbsolutePath.StartsWith("/devtools/page/", StringComparison.Ordinal))
                throw new InvalidOperationException("Unexpected WebView2 endpoint");
            socket.Options.Proxy = null;
            using var deadline = new CancellationTokenSource(2000);
            socket.ConnectAsync(url, deadline.Token).GetAwaiter().GetResult();
        }

        public string Exchange(string request)
        {
            using var deadline = new CancellationTokenSource(2000);
            var input = new ArraySegment<byte>(Encoding.UTF8.GetBytes(request));
            socket.SendAsync(input, WebSocketMessageType.Text, true, deadline.Token).GetAwaiter().GetResult();
            var buffer = new ArraySegment<byte>(new byte[8192]);
            using var reply = new MemoryStream();
            while (reply.Length < 65536)
            {
                var part = socket.ReceiveAsync(buffer, deadline.Token).GetAwaiter().GetResult();
                if (part.MessageType != WebSocketMessageType.Text) break;
                reply.Write(buffer.Array, 0, part.Count);
                if (part.EndOfMessage) return Encoding.UTF8.GetString(reply.ToArray());
            }
            throw new InvalidOperationException("Unexpected response from the private sidebar");
        }

        public void Dispose() { socket.Dispose(); }
    }

    // Match the extra pair of white inner corners in the reported screenshot. Both
    // runs start at a physical panel edge. Exclude the intended top/bottom rounding.
    public sealed class EdgeSample
    {
        public int PeakRow = -1, LeftWhitePx, RightWhitePx, PairedRows, LongestSequence;
        public bool Fault => LongestSequence >= 2;
    }

    public static EdgeSample MeasureEdges(byte[] pixels, int stride, int x, int y, int w, int h, int radius)
    {
        if (stride <= 0 || x < 0 || y < 0 || w < 40 || h <= 2 * radius || radius <= 0
            || (x + w) * 4 > stride || (y + h) * stride > pixels.Length)
            throw new ArgumentException("Invalid 32-bit physical sidebar crop");
        int Run(int row, int start, int direction)
        {
            int n = 0;
            for (; n < Math.Min(w / 3, radius + 5); n++)
            {
                int i = (row + y) * stride + (x + start + direction * n) * 4;
                int lo = Math.Min(pixels[i], Math.Min(pixels[i + 1], pixels[i + 2]));
                int hi = Math.Max(pixels[i], Math.Max(pixels[i + 1], pixels[i + 2]));
                if (lo < 248 || hi - lo > 4) break;
            }
            return n;
        }
        var sample = new EdgeSample();
        int consecutive = 0;
        for (int row = radius + 1; row < h - radius - 1; row++)
        {
            int left = Run(row, 0, 1);
            int right = Run(row, w - 1, -1);
            if (Math.Min(left, right) > Math.Min(sample.LeftWhitePx, sample.RightWhitePx))
            {
                sample.PeakRow = row;
                sample.LeftWhitePx = left;
                sample.RightWhitePx = right;
            }
            if (Math.Min(left, right) < 4) { consecutive = 0; continue; }
            sample.PairedRows++;
            sample.LongestSequence = Math.Max(sample.LongestSequence, ++consecutive);
        }
        return sample;
    }
}
