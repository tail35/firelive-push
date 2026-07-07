# Self-test: launch firepush, click login button, then click close button
# Verify dialog opens and closes via stderr debug logs

Add-Type @"
using System;
using System.Runtime.InteropServices;
using System.Text;
public class Win32 {
    [DllImport("user32.dll")]
    public static extern IntPtr FindWindow(string? lpClassName, string lpWindowName);
    [DllImport("user32.dll")]
    public static extern IntPtr FindWindowEx(IntPtr hwndParent, IntPtr hwndChildAfter, string? lpszClass, string? lpszWindow);
    [DllImport("user32.dll")]
    public static extern bool SetForegroundWindow(IntPtr hWnd);
    [DllImport("user32.dll")]
    public static extern bool GetWindowRect(IntPtr hWnd, out RECT lpRect);
    [DllImport("user32.dll")]
    public static extern bool PostMessage(IntPtr hWnd, uint Msg, IntPtr wParam, IntPtr lParam);
    [DllImport("user32.dll")]
    public static extern uint MapVirtualKey(uint uCode, uint uMapType);
    [DllImport("user32.dll")]
    public static extern void mouse_event(uint dwFlags, uint dx, uint dy, uint dwData, int dwExtraInfo);
    [DllImport("user32.dll")]
    public static extern bool SetCursorPos(int X, int Y);
    [DllImport("user32.dll")]
    public static extern bool GetCursorPos(out POINT lpPoint);
}
public struct RECT { public int Left, Top, Right, Bottom; }
public struct POINT { public int X, Y; }

public class TestClicks {
    const uint WM_LBUTTONDOWN = 0x0201;
    const uint WM_LBUTTONUP = 0x0202;
    const uint MK_LBUTTON = 0x0001;
    const uint MOUSEEVENTF_LEFTDOWN = 0x0002;
    const uint MOUSEEVENTF_LEFTUP = 0x0004;

    public static void SendClick(IntPtr hwnd, int x, int y) {
        // Try both: SetCursorPos + mouse_event vs PostMessage
        // SetCursorPos first
        SetCursorPos(x, y);
        System.Threading.Thread.Sleep(50);
        mouse_event(MOUSEEVENTF_LEFTDOWN, 0, 0, 0, 0);
        System.Threading.Thread.Sleep(50);
        mouse_event(MOUSEEVENTF_LEFTUP, 0, 0, 0, 0);
        System.Threading.Thread.Sleep(100);
    }

    public static IntPtr FindFirepush() {
        var handles = new System.Collections.Generic.List<IntPtr>();
        System.Diagnostics.Process[] procs = System.Diagnostics.Process.GetProcessesByName("firepush");
        foreach (var p in procs) {
            if (p.MainWindowHandle != IntPtr.Zero) {
                return p.MainWindowHandle;
            }
        }
        return IntPtr.Zero;
    }
}
"@

# Launch firepush
$exe = "D:\work6\allproject_wm\saas-live\saas-live-firepush-gpui-compoent\firepush\target\release\firepush.exe"

# Kill any existing
Stop-Process -Name "firepush" -Force -ErrorAction SilentlyContinue
Start-Sleep 1

# Start with output capture
$proc = Start-Process -FilePath $exe -PassThru -RedirectStandardError "$env:TEMP\firepush_err.txt" -RedirectStandardOutput "$env:TEMP\firepush_out.txt"

# Wait for window
Start-Sleep 3

$hwnd = [TestClicks]::FindFirepush()
Write-Host "Firepush window handle: $hwnd"

if ($hwnd -eq [IntPtr]::Zero) {
    Write-Host "ERROR: Could not find firepush window"
    $proc.Kill()
    exit 1
}

# Get window rect
$rect = New-Object RECT
[Win32]::GetWindowRect($hwnd, [ref]$rect)
Write-Host "Window rect: $($rect.Left), $($rect.Top), $($rect.Right), $($rect.Bottom)"

# Position: login button is at top-right of titlebar, roughly x = right - 260, y = top + 5
$loginX = $rect.Right - 260
$loginY = $rect.Top + 5

Write-Host "Clicking LOGIN at ($loginX, $loginY)"
[TestClicks]::SendClick($hwnd, $loginX, $loginY)

# Wait for dialog
Start-Sleep 1

# Now dialog should be open. Click close button (✕) at center of dialog header
# Dialog is centered, title bar with ✕ at right edge
$centerX = ($rect.Left + $rect.Right) / 2
$centerY = ($rect.Top + $rect.Bottom) / 2
# Close button is at right edge of the centered card, roughly +200 from center
$closeX = [int]($centerX + 195)
$closeY = [int]($centerY - 190)

Write-Host "Clicking CLOSE at ($closeX, $closeY)"
[TestClicks]::SendClick($hwnd, $closeX, $closeY)

Start-Sleep 1

# Stop
$proc.Kill()
Start-Sleep 1

# Read logs
Write-Host ""
Write-Host "═══════════ STDERR (debug logs) ═══════════"
Get-Content "$env:TEMP\firepush_err.txt" -ErrorAction SilentlyContinue

Write-Host ""
Write-Host "═══════════ ANALYSIS ═══════════"
$err = Get-Content "$env:TEMP\firepush_err.txt" -ErrorAction SilentlyContinue | Out-String
if ($err -match "\[DEBUG\] dlg_fullscreen") {
    Write-Host "PASS: Dialog opened (DEBUG log seen)"
} else {
    Write-Host "FAIL: Dialog did NOT open (no DEBUG log)"
}
if ($err -match "\[CLOSE-BTN\]") {
    Write-Host "PASS: Close button clicked (CLOSE-BTN log seen)"
} else {
    Write-Host "FAIL: Close button did NOT respond (no CLOSE-BTN log)"
}
