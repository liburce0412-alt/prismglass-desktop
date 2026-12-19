using System;
using System.Diagnostics;
using System.Drawing;
using System.IO;
using System.Media;
using System.Runtime.InteropServices;
using System.Text;
using System.Web.Script.Serialization;
using System.Windows.Forms;

// Use the same independent WinForms host pattern as the companion TouchTarget.
internal sealed class PhoneEditTarget : Form {
    const int WmCommand = 0x111, WmSetFont = 0x30, WmChar = 0x102;
    const int EnChange = 0x300, EmSetSel = 0xb1, EditorId = 101;
    const string Initial = "TEST-ALPHA 1234\r\n删除这里：甲乙丙\r\nReplacement: BLUE\r\nEmoji: 🌙";

    [DllImport("user32.dll")]
    static extern bool SetProcessDpiAwarenessContext(IntPtr awareness);
    [DllImport("user32.dll")]
    static extern bool SetProcessDPIAware();
    [DllImport("user32.dll", CharSet = CharSet.Unicode, SetLastError = true)]
    static extern IntPtr CreateWindowExW(int exStyle, string name, string title, int style,
        int x, int y, int width, int height, IntPtr parent, IntPtr id, IntPtr instance, IntPtr parameter);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)]
    static extern bool SetWindowTextW(IntPtr window, string value);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)]
    static extern int GetWindowTextLengthW(IntPtr window);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)]
    static extern int GetWindowTextW(IntPtr window, StringBuilder text, int length);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)]
    static extern int GetClassNameW(IntPtr window, StringBuilder text, int length);
    [DllImport("user32.dll")]
    static extern bool IsWindowUnicode(IntPtr window);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)]
    static extern IntPtr SendMessageW(IntPtr window, int message, IntPtr wparam, IntPtr lparam);
    [DllImport("user32.dll")]
    static extern bool MoveWindow(IntPtr window, int x, int y, int width, int height, bool redraw);
    [DllImport("user32.dll")]
    static extern IntPtr SetFocus(IntPtr window);
    [DllImport("gdi32.dll")]
    static extern bool DeleteObject(IntPtr objectHandle);

    readonly string statePath, marker, displayLabel;
    readonly Screen screen;
    readonly Label title = new Label(), clock = new Label(), detail = new Label();
    readonly Button tap = new Button(), tone = new Button(), close = new Button();
    readonly Timer timer = new Timer { Interval = 200 };
    readonly JavaScriptSerializer json = new JavaScriptSerializer();
    readonly SoundPlayer player;
    IntPtr editor, editorFont;
    int edits, taps, tones;
    bool closed;
    string currentSecond = "";

    PhoneEditTarget(string output, string label, string display, Screen target, bool compact, bool playOnce) {
        statePath = output;
        marker = label;
        displayLabel = display;
        screen = target;
        Text = "PrismGlass Phone Edit " + marker;
        StartPosition = FormStartPosition.Manual;
        var area = screen.WorkingArea;
        int width = Math.Min(area.Width, compact ? 980 : 1800);
        int height = Math.Min(area.Height, compact ? 660 : 1040);
        Bounds = new Rectangle(area.Left + (area.Width - width) / 2,
            area.Top + (area.Height - height) / 2, width, height);
        MinimumSize = new Size(580, 440);
        BackColor = Color.FromArgb(15, 29, 44);
        ForeColor = Color.WhiteSmoke;
        Font = new Font("Microsoft YaHei UI", 15);
        title.Text = marker + "  /  投屏测试";
        title.Font = new Font("Microsoft YaHei UI", compact ? 25 : 38, FontStyle.Bold);
        title.ForeColor = Color.FromArgb(244, 223, 113);
        clock.Font = new Font("Consolas", compact ? 44 : 62, FontStyle.Bold);
        clock.ForeColor = Color.FromArgb(136, 238, 212);
        detail.Text = displayLabel + "   ·   " + screen.DeviceName + "   ·   合成文字";
        tap.Text = "点按 0";
        tone.Text = "测试短音";
        close.Text = "关闭";
        foreach (var button in new[] { tap, tone, close }) {
            button.ForeColor = Color.FromArgb(15, 31, 50);
            button.BackColor = Color.FromArgb(216, 234, 246);
        }
        Controls.AddRange(new Control[] { title, clock, detail, tap, tone, close });
        tap.Click += delegate { CountTap(); };
        tone.Click += delegate { PlayTone(); };
        close.Click += delegate { Close(); };
        player = new SoundPlayer(ToneWave());
        editorFont = new Font("Microsoft YaHei UI", compact ? 20 : 28).ToHfont();
        timer.Tick += delegate { UpdateClock(); };
        Resize += delegate { LayoutControls(); };
        FormClosing += delegate { closed = true; timer.Stop(); WriteState(); };
        Shown += delegate {
            UpdateClock();
            SetFocus(editor);
            SendMessageW(editor, EmSetSel, new IntPtr(Initial.Length), new IntPtr(Initial.Length));
            if (playOnce) PlayTone();
            timer.Start();
        };
    }

    protected override void OnHandleCreated(EventArgs e) {
        base.OnHandleCreated(e);
        const int child = 0x40000000, visible = 0x10000000, tabStop = 0x10000;
        const int vscroll = 0x200000, multiline = 4, wantReturn = 0x1000, autoScroll = 0x40;
        editor = CreateWindowExW(0x200, "EDIT", Initial,
            child | visible | tabStop | vscroll | multiline | wantReturn | autoScroll,
            1, 1, 1, 1, Handle, new IntPtr(EditorId), IntPtr.Zero, IntPtr.Zero);
        if (editor == IntPtr.Zero) throw new System.ComponentModel.Win32Exception();
        SendMessageW(editor, WmSetFont, editorFont, new IntPtr(1));
        LayoutControls();
    }

    void LayoutControls() {
        int width = ClientSize.Width, height = ClientSize.Height;
        int gap = Math.Max(20, Math.Min(48, width / 26));
        int clockHeight = Math.Min(126, Math.Max(64, height / 7));
        title.SetBounds(gap, gap / 2, width - 2 * gap, title.Font.Height + 8);
        clock.SetBounds(gap, title.Bottom + 4, width - 2 * gap, clockHeight);
        detail.SetBounds(gap, clock.Bottom + 4, width - 2 * gap, 33);
        int row = Math.Max(detail.Bottom + 60, height - gap - 55);
        int buttonWidth = Math.Min(230, (width - 2 * gap - 24) / 3);
        tap.SetBounds(gap, row, buttonWidth, 49);
        tone.SetBounds(tap.Right + 12, row, buttonWidth, 49);
        close.SetBounds(tone.Right + 12, row, buttonWidth, 49);
        if (editor != IntPtr.Zero)
            MoveWindow(editor, gap, detail.Bottom + 8, Math.Max(1, width - 2 * gap),
                Math.Max(1, row - detail.Bottom - 20), true);
    }

    protected override void WndProc(ref Message message) {
        base.WndProc(ref message);
        long command = message.WParam.ToInt64();
        if (message.Msg == WmCommand && (command & 65535) == EditorId &&
            (command >> 16 & 65535) == EnChange && editor != IntPtr.Zero) {
            edits++;
            WriteState();
        }
    }

    void CountTap() {
        taps++;
        tap.Text = "点按 " + taps;
        WriteState();
    }

    void PlayTone() {
        player.Play();
        tones++;
        WriteState();
    }

    void UpdateClock() {
        string second = DateTime.Now.ToString("HH:mm:ss");
        if (second == currentSecond) return;
        currentSecond = second;
        clock.Text = second;
        WriteState();
    }

    string ControlText() {
        var value = new StringBuilder(GetWindowTextLengthW(editor) + 1);
        GetWindowTextW(editor, value, value.Capacity);
        return value.ToString();
    }

    string EditorClass() {
        var name = new StringBuilder(32);
        GetClassNameW(editor, name, name.Capacity);
        return name.ToString();
    }

    void WriteState() {
        if (editor == IntPtr.Zero) return;
        var payload = new {
            pid = Process.GetCurrentProcess().Id, hwnd = Handle.ToInt64(), editorHwnd = editor.ToInt64(),
            title = Text, marker, display = displayLabel, source = screen.DeviceName,
            bounds = new[] { Bounds.Left, Bounds.Top, Bounds.Right, Bounds.Bottom },
            clock = currentSecond, unicode = IsWindowUnicode(editor), editorClass = EditorClass(),
            text = ControlText(), edits, taps, tones, closed
        };
        string next = statePath + ".tmp";
        try {
            File.WriteAllText(next, json.Serialize(payload), new UTF8Encoding(false));
            if (File.Exists(statePath)) File.Replace(next, statePath, null);
            else File.Move(next, statePath);
        } catch (IOException) {
            // A concurrent status reader can briefly hold the report open.
        }
    }

    static MemoryStream ToneWave() {
        const int rate = 22050, frames = 6615;
        var wave = new MemoryStream();
        var output = new BinaryWriter(wave);
        output.Write(Encoding.ASCII.GetBytes("RIFF"));
        output.Write(36 + frames * 2);
        output.Write(Encoding.ASCII.GetBytes("WAVEfmt "));
        output.Write(16);
        output.Write((short)1);
        output.Write((short)1);
        output.Write(rate);
        output.Write(rate * 2);
        output.Write((short)2);
        output.Write((short)16);
        output.Write(Encoding.ASCII.GetBytes("data"));
        output.Write(frames * 2);
        for (int frame = 0; frame < frames; frame++) {
            int frequency = frame < frames / 2 ? 660 : 880;
            double fade = Math.Min(1, Math.Min(frame, frames - frame) / 300.0);
            output.Write((short)(4600 * fade * Math.Sin(frequency * 2 * Math.PI * frame / rate)));
        }
        output.Flush();
        wave.Position = 0;
        return wave;
    }

    int VerifyWithoutShowing() {
        var handle = Handle;
        UpdateClock();
        SetWindowTextW(editor, "夹具abc");
        SendMessageW(editor, EmSetSel, new IntPtr(2), new IntPtr(5));
        SendMessageW(editor, WmChar, new IntPtr('字'), new IntPtr(1));
        CountTap();
        closed = true;
        WriteState();
        return EditorClass() == "Edit" && IsWindowUnicode(editor) &&
            ControlText() == "夹具字" && taps == 1 && edits > 0 ? 0 : 1;
    }

    protected override void Dispose(bool disposing) {
        base.Dispose(disposing);
        if (!disposing) return;
        timer.Dispose();
        player.Dispose();
        if (editorFont != IntPtr.Zero) { DeleteObject(editorFont); editorFont = IntPtr.Zero; }
    }

    [STAThread]
    static int Main(string[] args) {
        if (args.Length != 7) return 2;
        if (!SetProcessDpiAwarenessContext(new IntPtr(-4))) SetProcessDPIAware();
        Screen target = Array.Find(Screen.AllScreens, screen =>
            string.Equals(screen.DeviceName, args[3], StringComparison.OrdinalIgnoreCase));
        if (target == null && args[0] == "verify") target = Screen.PrimaryScreen;
        if (target == null) return 3;
        Application.EnableVisualStyles();
        using (var form = new PhoneEditTarget(args[1], args[2], args[4], target, args[5] == "1", args[6] == "1")) {
            if (args[0] == "verify") return form.VerifyWithoutShowing();
            Application.Run(form);
            return 0;
        }
    }
}
