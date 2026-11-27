Add-Type @"
using System;
using System.Runtime.InteropServices;

public class Keyboard {
    [DllImport("user32.dll")]
    public static extern void keybd_event(
        byte bVk, byte bScan, uint dwFlags, UIntPtr dwExtraInfo);
}
"@

$NUMLOCK = 0xFC
$KEYUP   = 0x0002

while ($true) {
    [Keyboard]::keybd_event($NUMLOCK, 0, 0, [UIntPtr]::Zero)
    [Keyboard]::keybd_event($NUMLOCK, 0, $KEYUP, [UIntPtr]::Zero)

    Start-Sleep -Seconds 60
}
