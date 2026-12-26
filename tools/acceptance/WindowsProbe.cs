using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.IO;
using System.Runtime.InteropServices;
using System.Text;
using Microsoft.Win32.SafeHandles;

namespace NativeKit.Acceptance
{
    // Keep the process object alive for the entire observation. A recycled PID
    // must never cause a wait to switch to a different process instance.
    public sealed class NativeTarget : IDisposable
    {
        private readonly SafeProcessHandle process;
        private readonly int id;

        private NativeTarget(SafeProcessHandle process, int id)
        {
            this.process = process;
            this.id = id;
        }

        public void Dispose() => process.Dispose();

        private static string FullPath(string path)
        {
            if (!Path.IsPathFullyQualified(path) || path.IndexOf('\0') >= 0)
                throw new ArgumentException();
            string full = Path.GetFullPath(path);
            if (full.StartsWith(@"\\?\UNC\", StringComparison.OrdinalIgnoreCase))
                return @"\\" + full.Substring(8);
            return full.StartsWith(@"\\?\", StringComparison.Ordinal) ? full.Substring(4) : full;
        }

        public static NativeTarget Open(int id, string executable)
        {
            const uint QueryLimitedInformation = 0x1000, Synchronize = 0x100000;
            string expected = FullPath(executable);
            var handle = OpenProcess(QueryLimitedInformation | Synchronize, false, id);
            try
            {
                var path = new StringBuilder(32768);
                int length = path.Capacity;
                if (handle.IsInvalid || GetProcessId(handle) != id ||
                    !QueryFullProcessImageNameW(handle, 0, path, ref length) ||
                    !String.Equals(expected, FullPath(path.ToString()), StringComparison.OrdinalIgnoreCase) ||
                    Exited(handle, 0))
                    throw new InvalidOperationException();
                return new NativeTarget(handle, id);
            }
            catch
            {
                handle.Dispose();
                throw;
            }
        }

        private static bool Exited(SafeProcessHandle handle, int milliseconds)
        {
            const uint Signaled = 0, Timeout = 258;
            uint result = WaitForSingleObject(handle, milliseconds);
            if (result == Signaled) return true;
            if (result == Timeout) return false;
            throw new InvalidOperationException();
        }

        private static int Remaining(Stopwatch clock, int timeoutMs) =>
            (int)Math.Max(0L, timeoutMs - clock.ElapsedMilliseconds);

        public static string WaitExit(NativeTarget[] targets, int timeoutMs, uint[] expectedExitCodes = null)
        {
            if (targets == null || targets.Length == 0 || timeoutMs <= 0 ||
                (expectedExitCodes != null && expectedExitCodes.Length != targets.Length))
                return "invalid_input";
            foreach (var target in targets)
                if (target == null || target.process.IsClosed) return "invalid_input";

            // A terminated process stays signaled. Sequential waits avoid the
            // OS handle-count limit while sharing a single monotonic deadline.
            var clock = Stopwatch.StartNew();
            foreach (var target in targets)
            {
                int left = Remaining(clock, timeoutMs);
                if (left == 0 || !Exited(target.process, left)) return "timeout";
            }
            if (expectedExitCodes == null) return "ok";

            // Only query signaled handles. A terminated process can legitimately
            // return 259, the same DWORD as STILL_ACTIVE on a running process.
            bool mismatch = false;
            for (int i = 0; i < targets.Length; i++)
            {
                if (!GetExitCodeProcess(targets[i].process, out uint actual)) return "probe_failed";
                mismatch |= actual != expectedExitCodes[i];
            }
            return mismatch ? "exit_code_mismatch" : "ok";
        }

        public string WaitWindow(int timeoutMs, int stableSamples)
        {
            if (process.IsClosed || timeoutMs <= 0 || stableSamples <= 0)
                return "invalid_input";
            var clock = Stopwatch.StartNew();
            IntPtr previous = IntPtr.Zero;
            int samples = 0;
            while (Remaining(clock, timeoutMs) > 0)
            {
                if (Exited(process, 0)) return "process_exited";
                IntPtr current = Sample(previous, clock, timeoutMs);
                if (Exited(process, 0)) return "process_exited";
                if (current != previous || current == IntPtr.Zero) samples = 0;
                previous = current;
                int left = Remaining(clock, timeoutMs);
                if (left == 0) break;
                if (current != IntPtr.Zero && ++samples >= stableSamples) return "ok";
                if (Exited(process, Math.Min(50, left))) return "process_exited";
            }
            return "timeout";
        }

        private IntPtr Sample(IntPtr previous, Stopwatch clock, int timeoutMs)
        {
            var windows = new List<IntPtr>();
            bool completed = EnumWindows((window, unused) =>
            {
                if (GetWindowThreadProcessId(window, out int owner) != 0 && owner == id)
                    windows.Add(window);
                return Remaining(clock, timeoutMs) > 0;
            }, IntPtr.Zero);
            if (!completed && Remaining(clock, timeoutMs) > 0) throw new InvalidOperationException();

            // A z-order change must not invalidate an otherwise stable window.
            if (windows.Remove(previous)) windows.Insert(0, previous);
            foreach (IntPtr window in windows)
            {
                if (Remaining(clock, timeoutMs) == 0) break;
                if (!Visible(window)) continue;
                int left = Remaining(clock, timeoutMs);
                if (left == 0 || Exited(process, 0)) break;
                const uint WmNull = 0, Block = 1, AbortIfHung = 2, ErrorOnExit = 32;
                SetLastError(0); // An aborted send need not set an error code.
                IntPtr sent = SendMessageTimeoutW(window, WmNull, IntPtr.Zero, IntPtr.Zero,
                    Block | AbortIfHung | ErrorOnExit, Math.Min(100, left), out _);
                if (sent != IntPtr.Zero)
                {
                    if (Visible(window)) return window;
                }
                else
                {
                    const int InvalidWindow = 1400, Timeout = 1460;
                    int error = Marshal.GetLastWin32Error();
                    if (error != 0 && error != InvalidWindow && error != Timeout && !Exited(process, 0))
                        throw new InvalidOperationException();
                }
            }
            return IntPtr.Zero;
        }

        private bool Visible(IntPtr window)
        {
            const int Cloaked = 14; // DWMWA_CLOAKED
            // Same-thread window procedures run inline without a timeout.
            uint thread = GetWindowThreadProcessId(window, out int owner);
            return thread != 0 && owner == id && thread != GetCurrentThreadId() &&
                IsWindowVisible(window) && !IsIconic(window) &&
                GetWindowRect(window, out Rect rect) && rect.Right > rect.Left && rect.Bottom > rect.Top &&
                MonitorFromWindow(window, 0) != IntPtr.Zero &&
                DwmGetWindowAttribute(window, Cloaked, out int hidden, sizeof(int)) == 0 && hidden == 0;
        }

        [StructLayout(LayoutKind.Sequential)]
        private struct Rect { public int Left, Top, Right, Bottom; }
        private delegate bool WindowCallback(IntPtr window, IntPtr context);

        [DllImport("kernel32.dll")]
        private static extern SafeProcessHandle OpenProcess(uint access, bool inherit, int id);
        [DllImport("kernel32.dll")]
        private static extern int GetProcessId(SafeProcessHandle process);
        [DllImport("kernel32.dll")]
        private static extern uint GetCurrentThreadId();
        [DllImport("kernel32.dll")]
        private static extern void SetLastError(uint error);
        [DllImport("kernel32.dll", CharSet = CharSet.Unicode, ExactSpelling = true)]
        private static extern bool QueryFullProcessImageNameW(
            SafeProcessHandle process, int flags, StringBuilder path, ref int size);
        [DllImport("kernel32.dll")]
        private static extern uint WaitForSingleObject(SafeProcessHandle process, int milliseconds);
        [DllImport("kernel32.dll")]
        private static extern bool GetExitCodeProcess(SafeProcessHandle process, out uint exitCode);
        [DllImport("user32.dll")]
        private static extern bool EnumWindows(WindowCallback callback, IntPtr context);
        [DllImport("user32.dll")]
        private static extern uint GetWindowThreadProcessId(IntPtr window, out int processId);
        [DllImport("user32.dll")]
        private static extern bool IsWindowVisible(IntPtr window);
        [DllImport("user32.dll")]
        private static extern bool IsIconic(IntPtr window);
        [DllImport("user32.dll")]
        private static extern bool GetWindowRect(IntPtr window, out Rect rect);
        [DllImport("user32.dll")]
        private static extern IntPtr MonitorFromWindow(IntPtr window, int flags);
        [DllImport("dwmapi.dll")]
        private static extern int DwmGetWindowAttribute(IntPtr window, int key, out int value, int size);
        [DllImport("user32.dll", ExactSpelling = true, SetLastError = true)]
        private static extern IntPtr SendMessageTimeoutW(IntPtr window, uint message,
            IntPtr wParam, IntPtr lParam, uint flags, int timeoutMs, out UIntPtr result);
    }
}
