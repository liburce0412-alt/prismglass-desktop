// Load an existing Unicode Shell link without resolving, launching, saving or searching for it.
// WScript.Shell.CreateShortcut is also a constructor and comparing TargetPath strings alone
// does not establish which file an environment, 8.3 or reparse spelling actually names.
using System;
using System.IO;
using System.ComponentModel;
using System.Runtime.InteropServices;
using System.Runtime.InteropServices.ComTypes;
using System.Text;
using Microsoft.Win32.SafeHandles;

namespace PrismGlass.Validation {
    public static class InstallerShortcut {
        [ComImport, Guid("00021401-0000-0000-C000-000000000046")]
        private class ShellLink { }
        [ComImport, Guid("000214F9-0000-0000-C000-000000000046"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
        private interface IShellLinkW {
            void GetPath([Out, MarshalAs(UnmanagedType.LPWStr)] StringBuilder path, int capacity, IntPtr findData, uint flags);
            void GetIDList(out IntPtr list);
            void SetIDList(IntPtr list);
            void GetDescription([Out, MarshalAs(UnmanagedType.LPWStr)] StringBuilder description, int capacity);
            void SetDescription([MarshalAs(UnmanagedType.LPWStr)] string description);
            void GetWorkingDirectory([Out, MarshalAs(UnmanagedType.LPWStr)] StringBuilder directory, int capacity);
            void SetWorkingDirectory([MarshalAs(UnmanagedType.LPWStr)] string directory);
            void GetArguments([Out, MarshalAs(UnmanagedType.LPWStr)] StringBuilder args, int capacity);
            void SetArguments([MarshalAs(UnmanagedType.LPWStr)] string args);
            void GetHotkey(out short value);
            void SetHotkey(short value);
            void GetShowCmd(out int value);
            void SetShowCmd(int value);
            void GetIconLocation([Out, MarshalAs(UnmanagedType.LPWStr)] StringBuilder value, int capacity, out int index);
            void SetIconLocation([MarshalAs(UnmanagedType.LPWStr)] string value, int index);
            void SetRelativePath([MarshalAs(UnmanagedType.LPWStr)] string value, uint reserved);
            void Resolve(IntPtr owner, uint flags);
            void SetPath([MarshalAs(UnmanagedType.LPWStr)] string path);
        }
        [DllImport("kernel32.dll", CharSet=CharSet.Unicode, SetLastError=true)]
        private static extern uint GetFinalPathNameByHandleW(SafeFileHandle file, StringBuilder path, uint capacity, uint flags);
        private static string FinalPath(string path) {
            if (!Path.IsPathFullyQualified(path) || !IsLocalDrive(path))
                throw new IOException("Expected an absolute local drive path: " + Display(path));
            using (var file = File.OpenHandle(path, FileMode.Open, FileAccess.Read, FileShare.ReadWrite | FileShare.Delete)) {
                var result = new StringBuilder(32768);
                uint count = GetFinalPathNameByHandleW(file, result, (uint)result.Capacity, 0);
                if (count == 0) throw new Win32Exception(Marshal.GetLastWin32Error());
                if (count >= result.Capacity) throw new IOException("Final path too long");
                return result.ToString();
            }
        }
        private static bool IsLocalDrive(string path) {
            return path.Length >= 3 && ((path[0] >= 'A' && path[0] <= 'Z') || (path[0] >= 'a' && path[0] <= 'z')) &&
                path[1] == ':' && (path[2] == '\\' || path[2] == '/');
        }
        private static string Display(string value) {
            if (value == null) return "<null>";
            return value.Substring(0, Math.Min(384, value.Length)).Replace("\r", " ").Replace("\n", " ");
        }
        // Test fixtures only: 2.0.1's tests/TestAppLibrary.cs uses these Unicode
        // COM calls because WScript's ANSI shortcut writer fails on English Windows.
        // Never use this method to create or modify the installed Start Menu entry.
        public static void WriteSyntheticLink(string rootPath, string linkPath, string targetPath, string args) {
            var root = new DirectoryInfo(rootPath);
            var link = new FileInfo(linkPath);
            var target = new FileInfo(targetPath);
            if (root.Parent == null || !String.Equals(root.Parent.FullName.TrimEnd(Path.DirectorySeparatorChar),
                    Path.GetTempPath().TrimEnd(Path.DirectorySeparatorChar), StringComparison.OrdinalIgnoreCase) ||
                !root.Name.StartsWith("prismglass-shortcut-", StringComparison.Ordinal) ||
                !String.Equals(root.FullName, link.DirectoryName, StringComparison.OrdinalIgnoreCase) ||
                !String.Equals(root.FullName, target.DirectoryName, StringComparison.OrdinalIgnoreCase) ||
                !String.Equals(link.Extension, ".lnk", StringComparison.OrdinalIgnoreCase) ||
                link.Exists || !target.Exists) throw new IOException("Fresh fixture files inside this temporary directory are required");
            object shell = new ShellLink();
            try {
                var writer = (IShellLinkW)shell;
                writer.SetPath(target.FullName);
                writer.SetArguments(args);
                ((IPersistFile)shell).Save(link.FullName, true);
            } finally { Marshal.FinalReleaseComObject(shell); }
        }

        public static string VerifiedTarget(string shortcutPath, string expectedPath) {
            var linkFile = new FileInfo(shortcutPath);
            if (!linkFile.Exists || !String.Equals(linkFile.Extension, ".lnk", StringComparison.OrdinalIgnoreCase))
                throw new IOException("Existing .lnk required: " + Display(shortcutPath));
            var buffer = new StringBuilder(32768);
            string raw = "", resolved = "", actualFinal = "", expectedFinal = "";
            object shell = new ShellLink();
            try {
                ((IPersistFile)shell).Load(linkFile.FullName, 0); // STGM_READ, never CreateShortcut or Resolve
                var link = (IShellLinkW)shell;
                link.GetPath(buffer, buffer.Capacity, IntPtr.Zero, 4); // SLGP_RAWPATH, can contain %variables%
                raw = buffer.ToString();
                buffer.Clear();
                link.GetPath(buffer, buffer.Capacity, IntPtr.Zero, 0); // shell's full path, no network search
                resolved = buffer.ToString();
                buffer.Clear();
                link.GetArguments(buffer, buffer.Capacity);
                if (buffer.Length != 0) throw new IOException("Unexpected shortcut arguments");
                string target = Environment.ExpandEnvironmentVariables(String.IsNullOrWhiteSpace(resolved) ? raw : resolved);
                expectedFinal = FinalPath(expectedPath);
                actualFinal = FinalPath(target);
                if (!String.Equals(actualFinal, expectedFinal, StringComparison.OrdinalIgnoreCase))
                    throw new IOException("Different final target");
                return target; // run --build-info through the verified shortcut target, never a fallback to expected
            } catch (Exception ex) {
                throw new IOException("Installer shortcut verification: " + ex.Message +
                    " | link=[" + Display(linkFile.FullName) + "] expected=[" + Display(expectedPath) +
                    "] raw=[" + Display(raw) + "] resolved=[" + Display(resolved) + "] expectedFinal=[" +
                    Display(expectedFinal) + "] actualFinal=[" + Display(actualFinal) + "]", ex);
            } finally {
                Marshal.FinalReleaseComObject(shell);
            }
        }
    }
}
