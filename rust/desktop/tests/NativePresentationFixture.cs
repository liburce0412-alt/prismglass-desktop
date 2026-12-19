using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.Runtime.InteropServices;
using System.Text;
using System.Threading;

public static class NativePresentationFixture
{
    [StructLayout(LayoutKind.Sequential)]
    public struct Rect { public int Left, Top, Right, Bottom; }
    [StructLayout(LayoutKind.Sequential)]
    struct Point { public int X, Y; }
    [StructLayout(LayoutKind.Sequential)]
    struct InputInfo { public uint Size, Tick; }
    [StructLayout(LayoutKind.Sequential)]
    struct Message { public IntPtr Window; public uint Id; public UIntPtr W; public IntPtr L; public uint Time; public Point Pt; public uint Private; }
    [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)]
    struct MonitorInfo { public uint Size; public Rect Area, Work; public uint Flags; [MarshalAs(UnmanagedType.ByValTStr, SizeConst = 32)] public string Device; }

    delegate bool Visit(IntPtr hwnd, IntPtr data);
    [DllImport("user32.dll")] static extern bool EnumWindows(Visit visit, IntPtr data);
    [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr hwnd, out uint pid);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern int GetWindowTextW(IntPtr hwnd, StringBuilder text, int size);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern int GetClassNameW(IntPtr hwnd, StringBuilder text, int size);
    [DllImport("user32.dll")] static extern bool IsWindowVisible(IntPtr hwnd);
    [DllImport("user32.dll")] static extern bool GetWindowRect(IntPtr hwnd, out Rect bounds);
    [DllImport("user32.dll")] static extern IntPtr MonitorFromWindow(IntPtr hwnd, uint flags);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern bool GetMonitorInfoW(IntPtr monitor, ref MonitorInfo info);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern bool EnumDisplaySettingsW(string name, int mode, [In, Out]byte[] data);
    [DllImport("user32.dll")] static extern IntPtr SetThreadDpiAwarenessContext(IntPtr value);
    [DllImport("user32.dll")] static extern uint GetDpiForWindow(IntPtr hwnd);
    [DllImport("user32.dll")] static extern bool GetLastInputInfo(ref InputInfo info);
    [DllImport("user32.dll")] static extern short GetAsyncKeyState(int key);
    [DllImport("kernel32.dll")] static extern uint GetTickCount();
    [DllImport("user32.dll")] static extern bool GetPhysicalCursorPos(out Point point);
    [DllImport("user32.dll")] static extern bool SetPhysicalCursorPos(int x, int y);
    [DllImport("user32.dll")] static extern bool GetClipCursor(out Rect clip);
    [DllImport("user32.dll")] static extern IntPtr WindowFromPoint(Point point);
    [DllImport("user32.dll")] static extern IntPtr GetAncestor(IntPtr window, uint flags);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern IntPtr FindWindowExW(IntPtr parent, IntPtr after, string className, string title);
    [DllImport("user32.dll")] static extern IntPtr GetDlgItem(IntPtr window, int id);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern IntPtr SendMessageW(IntPtr window, uint msg, IntPtr wp, IntPtr lp);
    [DllImport("user32.dll", CharSet = CharSet.Unicode, EntryPoint = "SendMessageW")] static extern IntPtr FindItem(IntPtr window, uint msg, IntPtr wp, string text);
    [DllImport("user32.dll", CharSet = CharSet.Unicode, SetLastError = true)] static extern bool PostMessageW(IntPtr window, uint msg, IntPtr wp, IntPtr lp);
    [DllImport("user32.dll", CharSet = CharSet.Unicode, SetLastError = true)] static extern IntPtr SendMessageTimeoutW(IntPtr window, uint msg, IntPtr wp, IntPtr lp, uint flags, uint timeout, out IntPtr result);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern bool PostThreadMessageW(uint thread, uint msg, IntPtr wp, IntPtr lp);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern IntPtr CreateWindowExW(uint ex, string cls, string title, uint style, int x, int y, int w, int h, IntPtr parent, IntPtr menu, IntPtr module, IntPtr parameter);
    [DllImport("user32.dll")] static extern bool ShowWindow(IntPtr window, int cmd);
    [DllImport("user32.dll")] static extern bool DestroyWindow(IntPtr window);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern int GetMessageW(out Message msg, IntPtr window, uint min, uint max);
    [DllImport("user32.dll")] static extern bool TranslateMessage(ref Message msg);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern IntPtr DispatchMessageW(ref Message msg);
    [DllImport("kernel32.dll")] static extern uint GetCurrentThreadId();
    [DllImport("kernel32.dll")] static extern IntPtr CreateWaitableTimerExW(IntPtr attributes, IntPtr name, uint flags, uint access);
    [DllImport("kernel32.dll")] static extern bool SetWaitableTimer(IntPtr timer, ref long due, int period, IntPtr callback, IntPtr param, bool resume);
    [DllImport("kernel32.dll")] static extern uint WaitForSingleObject(IntPtr handle, uint ms);
    [DllImport("kernel32.dll")] static extern bool CloseHandle(IntPtr handle);

    public sealed class Monitor { public Rect Bounds; public string Device; public int Hz; public uint Dpi; }
    public sealed class Phase { public string Name; public long Hwnd, StartQpc, EndQpc; public int Updates; public long[] PositionChanges; }

    [DllImport("user32.dll", EntryPoint="GetWindowLongW")] static extern int WindowStyle(IntPtr hwnd,int index);
    public static IntPtr Find(uint pid, string cls, string title, bool visibleOnly)
    {
        IntPtr result = IntPtr.Zero;
        var text = new StringBuilder(256);
        EnumWindows((hwnd, _) => {
            GetWindowThreadProcessId(hwnd, out uint owner);
            if (owner != pid || (visibleOnly && !IsWindowVisible(hwnd))) return true;
            GetClassNameW(hwnd, text, text.Capacity);
            string windowClass = text.ToString();
            if (visibleOnly && (windowClass=="PrismGlassRustWorkspace" || windowClass=="PrismGlassRustDockLyrics")
                && (WindowStyle(hwnd,-20)&0x80000)!=0) return true;
            if (windowClass != cls && (!cls.EndsWith("-", StringComparison.Ordinal)
                || !windowClass.StartsWith(cls, StringComparison.Ordinal))) return true;
            GetWindowTextW(hwnd, text, text.Capacity);
            if (!text.ToString().StartsWith(title, StringComparison.Ordinal)) return true;
            result = hwnd;
            return false;
        }, IntPtr.Zero);
        return result;
    }

    public static Monitor GetMonitor(IntPtr window)
    {
        var info = new MonitorInfo { Size = (uint)Marshal.SizeOf<MonitorInfo>() };
        var mode = new byte[220];
        mode[68] = 220;
        if (!GetMonitorInfoW(MonitorFromWindow(window, 2), ref info)
            || !EnumDisplaySettingsW(info.Device, -1, mode))
            throw new InvalidOperationException("Selected monitor mode could not be read");
        return new Monitor { Bounds = info.Area, Device = info.Device, Hz = BitConverter.ToInt32(mode, 184), Dpi = GetDpiForWindow(window) };
    }

    public static void Command(IntPtr window, int command)
    {
        if (!PostMessageW(window, 0x111, (IntPtr)command, IntPtr.Zero))
            throw new InvalidOperationException("Fixture command was not delivered");
    }

    public static void CloseWindow(IntPtr window)
    {
        if (window != IntPtr.Zero) PostMessageW(window, 0x10, IntPtr.Zero, IntPtr.Zero);
    }

    public static bool Owned(IntPtr window, uint pid) =>
        pid != 0 && window != IntPtr.Zero && GetWindowThreadProcessId(window, out uint owner) != 0 && owner == pid;

    // Match the owner found by the unique profile name to the expected host.
    // The packaged entry is a launcher and has its own, different process ID.
    public static uint HostProcess(IntPtr owner, Process entry, string binary)
    {
        if (entry.HasExited || owner == IntPtr.Zero || GetWindowThreadProcessId(owner, out uint pid) == 0)
            throw new InvalidOperationException("Missing test host");
        using (var process = Process.GetProcessById((int)pid))
        {
            if (process.StartTime < entry.StartTime || process.HasExited ||
                !string.Equals(process.MainModule.FileName, binary, StringComparison.OrdinalIgnoreCase))
                throw new InvalidOperationException("Unexpected desktop process for this test profile");
        }
        return pid;
    }

    public static void CloseOwned(IntPtr window, uint pid)
    {
        if (Owned(window, pid)) CloseWindow(window);
    }

    public sealed class Driver : IDisposable
    {
        readonly Point initial;
        Point last;
        uint input;
        readonly IntPtr dpi, timer;
        readonly string internalDisplay;
        readonly bool allowConcurrentInput;
        static readonly int[] buttons = { 1, 2, 4, 5, 6, 16, 17, 18, 27, 91, 92 };
        bool moved;

        // The parameterless driver is also used on the isolated non-input desktop.
        public Driver() : this(0, null) { }

        public Driver(bool allowConcurrentInput) : this(0, null, allowConcurrentInput) { }
        public Driver(int idleSeconds, string display) : this(idleSeconds, display, false) { }
        public Driver(int idleSeconds, string display, bool allowConcurrentInput)
        {
            this.allowConcurrentInput=allowConcurrentInput;
            internalDisplay = display;
            if (!allowConcurrentInput) input = LastInput();
            if (display != null && !allowConcurrentInput)
            {
                // LASTINPUTINFO and GetTickCount share the same 32-bit uptime clock.
                uint age = unchecked(GetTickCount() - input);
                if (idleSeconds < 1 || idleSeconds > 600 || age > int.MaxValue || age < idleSeconds * 1000)
                    throw new InvalidOperationException("Input desktop is active. Retry when idle.");
            }
            if (!allowConcurrentInput && !GetPhysicalCursorPos(out initial))
                throw new InvalidOperationException("Native input test setup failed");
            last = initial;
            if (display != null) Guard();
            dpi = SetThreadDpiAwarenessContext(new IntPtr(-4));
            if (dpi == IntPtr.Zero) throw new InvalidOperationException("Physical coordinates unavailable");
            timer = CreateWaitableTimerExW(IntPtr.Zero, IntPtr.Zero, 2, 0x100002);
            if (timer == IntPtr.Zero)
            {
                SetThreadDpiAwarenessContext(dpi);
                throw new InvalidOperationException("Native timer unavailable");
            }
        }

        static uint LastInput()
        {
            var info = new InputInfo { Size = 8 };
            if (!GetLastInputInfo(ref info)) throw new InvalidOperationException("Input ownership is unknown");
            return info.Tick;
        }

        public void Guard()
        {
            if (allowConcurrentInput) return;
            var latest=LastInput();
            if (latest != input) throw new InvalidOperationException("New Windows input arrived outside the fixture (previous "+input+", current "+latest+", expected pointer "+last.X+","+last.Y+")");
            if (internalDisplay != null)
                foreach (int key in buttons)
                    if ((GetAsyncKeyState(key) & 0x8000) != 0)
                        throw new InvalidOperationException("A mouse button or modifier is held.");
            if (!GetPhysicalCursorPos(out var actual))
                throw new InvalidOperationException("Could not read the physical pointer");
            int tolerance = internalDisplay == null ? 1 : 0;
            if (Math.Abs(actual.X - last.X) > tolerance || Math.Abs(actual.Y - last.Y) > tolerance)
                throw new InvalidOperationException("Pointer moved outside fixture coordinates (delta "
                    + (actual.X - last.X) + "," + (actual.Y - last.Y) + ")");
        }

        public void Wait(int milliseconds)
        {
            Guard();
            long end = Stopwatch.GetTimestamp() + Stopwatch.Frequency * milliseconds / 1000;
            while (Stopwatch.GetTimestamp() < end)
            {
                Pause(end);
                Guard();
            }
        }

        public void CheckWindow(IntPtr window, uint pid, bool onPanel)
        {
            Guard();
            if (!Owned(window, pid)) throw new InvalidOperationException("Test window changed ownership");
            if (!onPanel || internalDisplay == null) return;
            var monitor = GetMonitor(window);
            var b = monitor.Bounds;
            if (monitor.Device != internalDisplay || !GetWindowRect(window, out var r) ||
                r.Left < b.Left || r.Top < b.Top || r.Right > b.Right || r.Bottom > b.Bottom)
                throw new InvalidOperationException("Test window left the independent internal display");
        }

        public void Send(IntPtr window, uint pid, int command, bool onPanel)
        {
            CheckWindow(window, pid, onPanel);
            Command(window, command);
        }

        void Pause(long qpc)
        {
            long ttl = Math.Min(160000, Math.Max(1, (qpc - Stopwatch.GetTimestamp()) * 10000000 / Stopwatch.Frequency));
            long relative = -ttl;
            if (!SetWaitableTimer(timer, ref relative, 0, IntPtr.Zero, IntPtr.Zero, false)
                || WaitForSingleObject(timer, 1000) != 0)
                throw new InvalidOperationException("Fixture clock failed");
        }

        public bool MovePhysical(int x, int y, IntPtr expected)
        {
            if (allowConcurrentInput) throw new InvalidOperationException("Physical input is disabled in the concurrent fixture.");
            Guard();
            var point = new Point { X=x, Y=y };
            if (!GetClipCursor(out var clip) || x<clip.Left || x>=clip.Right || y<clip.Top || y>=clip.Bottom)
                throw new InvalidOperationException("Windows confines the mouse away from the selected Dock.");
            var hit=WindowFromPoint(point);
            if (expected!=IntPtr.Zero && hit!=expected) {
                var expectedClass=new StringBuilder(96); var actualClass=new StringBuilder(96);
                GetClassNameW(expected,expectedClass,96); GetClassNameW(hit,actualClass,96);
                throw new InvalidOperationException("The intended physical mouse target is covered at "+x+","+y+" ("+expectedClass+" / "+actualClass+").");
            }
            if (!SetPhysicalCursorPos(x,y)) throw new InvalidOperationException("Could not move the physical mouse.");
            moved=true; last=point;
            // SetPhysicalCursorPos can advance LASTINPUTINFO shortly after it returns.
            // Accept only the immediate update while the real cursor remains exactly at our target.
            Thread.Sleep(24);
            if (!GetPhysicalCursorPos(out var settled) || settled.X!=x || settled.Y!=y)
                throw new InvalidOperationException("The physical cursor was moved outside the test.");
            uint observed=LastInput();
            if (observed!=input && unchecked(GetTickCount()-observed)>35)
                throw new InvalidOperationException("Unrelated Windows input arrived during the move.");
            input=observed;
            return GetPhysicalCursorPos(out var actual) && actual.X==x && actual.Y==y
                && (expected==IntPtr.Zero || WindowFromPoint(point)==expected);
        }

        public Phase Sweep(string name, IntPtr window, uint pid, int milliseconds, bool message, bool visibleHit = true)
        {
            if (allowConcurrentInput && (!message || internalDisplay == null))
                throw new InvalidOperationException("Concurrent input requires internal, window-scoped messages.");
            // Only IsolatedPresentationFixture uses message input on a non-input desktop.
            bool isolated = message && !visibleHit && internalDisplay == null;
            if (!isolated) CheckWindow(window, pid, true);
            if (!GetWindowRect(window, out var rect)) throw new InvalidOperationException("Test surface moved or closed");
            if (!message && (!GetClipCursor(out var clip) || rect.Left < clip.Left
                || rect.Right > clip.Right || rect.Top < clip.Top || rect.Bottom > clip.Bottom))
                throw new InvalidOperationException("Windows currently confines the physical pointer away from the test surface");
            var result = new Phase { Name = name, Hwnd = window.ToInt64(), StartQpc = Stopwatch.GetTimestamp() };
            long budget = milliseconds * Stopwatch.Frequency / 1000;
            long interval = (Stopwatch.Frequency * 3) / 1000;
            int y = name == "Workbench glass pointer" ? rect.Top + (int)(20 * GetDpiForWindow(window) / 96)
                : (rect.Top + rect.Bottom) / 2;
            for (long now = result.StartQpc; now - result.StartQpc < budget; now = Stopwatch.GetTimestamp())
            {
                if (!isolated) Guard();
                double elapsed = (now - result.StartQpc) / (double)Stopwatch.Frequency;
                double x = 0.5 + 0.34 * Math.Sin(elapsed * 10);
                var point = new Point { X = rect.Left + (int)((rect.Right - rect.Left) * x), Y = y };
                if (!isolated || result.Updates % 20 == 0)
                {
                    var hit = isolated ? window : WindowFromPoint(point);
                    if (!Owned(window, pid) || !Owned(hit, pid) ||
                        (hit != window && GetAncestor(hit, 2) != GetAncestor(window, 2)))
                        throw new InvalidOperationException("Pointer target is outside the test surface");
                }
                if (message)
                {
                    int local = ((point.X - rect.Left) & 0xffff) | ((point.Y - rect.Top) << 16);
                    bool acknowledged = result.Updates % 20 == 0
                        ? SendMessageTimeoutW(window, 0x200, IntPtr.Zero, (IntPtr)local, 3, 100, out _) != IntPtr.Zero
                        : PostMessageW(window, 0x200, IntPtr.Zero, (IntPtr)local);
                    if (!acknowledged)
                        throw new InvalidOperationException(name + " pointer event " + result.Updates
                            + " was not acknowledged (Win32 " + Marshal.GetLastWin32Error() + ")");
                }
                else
                {
                    if (!SetPhysicalCursorPos(point.X, point.Y)) throw new InvalidOperationException("Fixture pointer update failed");
                    last = point;
                    moved = true;
                }
                result.Updates++;
                Pause(result.StartQpc + ((now - result.StartQpc) / interval + 1) * interval);
            }
            if (!isolated) CheckWindow(window, pid, true);
            result.EndQpc = Stopwatch.GetTimestamp();
            return result;
        }

        public Phase Reverse(IntPtr stage, IntPtr fixture, int repetitions, uint pid)
        {
            if (allowConcurrentInput) throw new InvalidOperationException("Stage focus requires an idle desktop.");
            CheckWindow(stage, pid, true);
            CheckWindow(fixture, (uint)Environment.ProcessId, true);
            var group = GetDlgItem(stage, 2);
            if (!Owned(group, pid) || SendMessageW(group, 0x18B, IntPtr.Zero, IntPtr.Zero).ToInt64() != 2)
                throw new InvalidOperationException("Expected two owned groups");
            var result = new Phase { Name = "Stage window switch", Hwnd = stage.ToInt64(), StartQpc = Stopwatch.GetTimestamp() };
            var changes = new List<long>();
            GetWindowRect(fixture, out var previous);
            for (int index = 0; index < repetitions; ++index)
            {
                CheckWindow(stage, pid, true);
                if (!Owned(group, pid) || !Owned(fixture, (uint)Environment.ProcessId))
                    throw new InvalidOperationException("Lost Stage test window");
                SendMessageW(group, 0x186, (IntPtr)(index % 2), IntPtr.Zero);
                Send(stage, pid, 5, true);
                result.Updates++;
                long end = Stopwatch.GetTimestamp() + Stopwatch.Frequency * (index == repetitions - 1 ? 380 : 135) / 1000;
                while (Stopwatch.GetTimestamp() < end)
                {
                    Guard();
                    if (GetWindowRect(fixture, out var actual) && (actual.Left != previous.Left || actual.Top != previous.Top
                        || actual.Right != previous.Right || actual.Bottom != previous.Bottom))
                    {
                        changes.Add(Stopwatch.GetTimestamp());
                        previous = actual;
                    }
                    Pause(Stopwatch.GetTimestamp() + Stopwatch.Frequency / 1000);
                }
            }
            result.EndQpc = Stopwatch.GetTimestamp();
            result.PositionChanges = changes.ToArray();
            return result;
        }

        public void Dispose()
        {
            try { Guard(); if (!allowConcurrentInput && moved) SetPhysicalCursorPos(initial.X, initial.Y); } catch (InvalidOperationException) { }
            if (timer != IntPtr.Zero) CloseHandle(timer);
            if (dpi != IntPtr.Zero) SetThreadDpiAwarenessContext(dpi);
        }
    }

    public sealed class StageWindows : IDisposable
    {
        readonly Thread worker;
        readonly ManualResetEventSlim ready = new ManualResetEventSlim(false);
        readonly string prefix = Guid.NewGuid().ToString("N");
        readonly IntPtr[] windows = new IntPtr[4];
        uint threadId;
        public IntPtr First { get { return windows[0]; } }

        public StageWindows(Rect area)
        {
            worker = new Thread(() => {
                SetThreadDpiAwarenessContext(new IntPtr(-4));
                threadId = GetCurrentThreadId();
                for (int index = 0; index < windows.Length; ++index)
                {
                    windows[index] = CreateWindowExW(0, "STATIC", "PrismGlass visual check " + prefix + "-" + index,
                        0x00cf0000, area.Left + 670 + index * 188, area.Top + 160 + (index % 2) * 340,
                        334, 252, IntPtr.Zero, IntPtr.Zero, IntPtr.Zero, IntPtr.Zero);
                    if (windows[index] != IntPtr.Zero) ShowWindow(windows[index], 4);
                }
                ready.Set();
                while (GetMessageW(out var msg, IntPtr.Zero, 0, 0) > 0) { TranslateMessage(ref msg); DispatchMessageW(ref msg); }
                foreach (IntPtr window in windows) if (window != IntPtr.Zero) DestroyWindow(window);
            });
            worker.IsBackground = true;
            worker.Start();
            if (!ready.Wait(4000) || Array.IndexOf(windows, IntPtr.Zero) >= 0) throw new InvalidOperationException("Could not open owned Stage test windows");
        }

        public void Merge(IntPtr stage, int group, Driver driver, uint pid)
        {
            driver.CheckWindow(stage, pid, true);
            var list = GetDlgItem(stage, 1);
            if (!Owned(list, pid)) throw new InvalidOperationException("Stage list unavailable");
            SendMessageW(list, 0x185, IntPtr.Zero, (IntPtr)(-1));
            for (int index = group * 2; index < group * 2 + 2; ++index)
            {
                driver.CheckWindow(windows[index], (uint)Environment.ProcessId, true);
                IntPtr item = FindItem(list, 0x1A2, (IntPtr)(-1), "PrismGlass visual check " + prefix + "-" + index);
                if (item.ToInt64() < 0) throw new InvalidOperationException("Owned Stage sample list entry was not found");
                SendMessageW(list, 0x185, (IntPtr)1, item);
            }
            driver.Send(stage, pid, 3, true);
        }

        public IntPtr Cards(IntPtr stage)
        {
            return FindWindowExW(stage, IntPtr.Zero, "PrismGlassRustStageCards", null);
        }

        public void Dispose()
        {
            if (threadId != 0) PostThreadMessageW(threadId, 0x12, IntPtr.Zero, IntPtr.Zero);
            worker.Join(3000);
            ready.Dispose();
        }
    }
}
