<#
.SYNOPSIS
    Automated Windows UI Automation verification for the PecoFence Settings window.
.DESCRIPTION
    Opens the live PecoFence Settings window via WM_APP_SHELL_COMMAND (OpenSettings),
    measures the WinUI 3 NavigationView PaneRoot, MenuItemsScrollViewer, and content
    ScrollViewer geometry across INITIAL -> COLLAPSE -> EXPAND states, asserts layout
    invariants (catching both the 280px blank-gap bug and the 48px MenuItemsScrollViewer
    initial-mount desync bug), and closes the Settings window cleanly.
#>
param(
    [int]$OpenWaitMs = 1500,
    [int]$ToggleWaitMs = 500,
    [switch]$KeepOpen
)

$ErrorActionPreference = "Stop"

Add-Type -AssemblyName UIAutomationClient
Add-Type -AssemblyName UIAutomationTypes
Add-Type @"
using System;
using System.Runtime.InteropServices;
public static class PecoWin32 {
    [DllImport("user32.dll", CharSet = CharSet.Unicode)]
    public static extern IntPtr FindWindowEx(IntPtr parent, IntPtr childAfter, string cls, string title);
    [DllImport("user32.dll")]
    public static extern bool PostMessage(IntPtr hwnd, uint msg, IntPtr wParam, IntPtr lParam);
    [DllImport("user32.dll")]
    public static extern uint GetWindowThreadProcessId(IntPtr hwnd, out uint pid);
}
"@

$ctrl = [PecoWin32]::FindWindowEx([IntPtr]::Zero, [IntPtr]::Zero, "PecoFence.Control", "PecoFence.Control.main")
if ($ctrl -eq [IntPtr]::Zero) {
    throw "PecoFence.Control.main not found; start PecoFence first."
}
[uint32]$pecoPid = 0
[PecoWin32]::GetWindowThreadProcessId($ctrl, [ref]$pecoPid) | Out-Null

# Open Settings via WM_APP_SHELL_COMMAND (0x800F), OpenSettings = 3
[PecoWin32]::PostMessage($ctrl, 0x800F, [IntPtr]3, [IntPtr]::Zero) | Out-Null
Start-Sleep -Milliseconds $OpenWaitMs

function Find-SettingsWindow([uint32]$targetPid) {
    $root = [System.Windows.Automation.AutomationElement]::RootElement
    $cond = New-Object System.Windows.Automation.PropertyCondition(
        [System.Windows.Automation.AutomationElement]::ProcessIdProperty,
        [int]$targetPid
    )
    $wins = $root.FindAll([System.Windows.Automation.TreeScope]::Children, $cond)
    foreach ($w in $wins) {
        if ($w.Current.ClassName -eq "WinUIDesktopWin32WindowClass") {
            return $w
        }
    }
    return $null
}

function Measure-Layout($sw) {
    $wr = $sw.Current.BoundingRectangle
    $all = $sw.FindAll([System.Windows.Automation.TreeScope]::Descendants, [System.Windows.Automation.Condition]::TrueCondition)
    $paneRoot = $null
    $menuScroll = $null
    $menuHost = $null
    $contentScroll = $null
    $paneTitle = $null

    foreach ($el in $all) {
        $aid = $el.Current.AutomationId
        $cls = $el.Current.ClassName
        $r = $el.Current.BoundingRectangle
        if ($r.Width -le 0 -and $r.Height -le 0) { continue }
        switch ($aid) {
            "PaneRoot"              { $paneRoot = $r }
            "MenuItemsScrollViewer" { $menuScroll = $r }
            "MenuItemsHost"         { $menuHost = $r }
            "PaneTitleTextBlock"    { $paneTitle = $el.Current.Name }
            "" {
                if ($cls -eq "ScrollViewer" -and $r.Width -gt 400) {
                    $contentScroll = $r
                }
            }
        }
    }

    return [PSCustomObject]@{
        WindowWidth   = [int]$wr.Width
        WindowHeight  = [int]$wr.Height
        PaneRootW     = if ($paneRoot) { [int]$paneRoot.Width } else { -1 }
        MenuScrollW   = if ($menuScroll) { [int]$menuScroll.Width } else { -1 }
        MenuHostW     = if ($menuHost) { [int]$menuHost.Width } else { -1 }
        ContentRelX   = if ($contentScroll) { [int]($contentScroll.Left - $wr.Left) } else { -1 }
        ContentW      = if ($contentScroll) { [int]$contentScroll.Width } else { -1 }
        PaneTitle     = $paneTitle
    }
}

function Assert-Expanded($m, $label) {
    if ($m.PaneRootW -lt 240 -or $m.MenuScrollW -lt 240 -or $m.ContentRelX -lt 260) {
        throw "[$label] Expected EXPANDED pane (~280px) with matching MenuItemsScrollViewer, got: $($m | ConvertTo-Json -Compress)"
    }
}

function Assert-Collapsed($m, $label) {
    if ($m.PaneRootW -gt 64 -or $m.MenuScrollW -gt 64 -or $m.ContentRelX -gt 72) {
        throw "[$label] Expected COLLAPSED pane (~48px) with no blank gap, got: $($m | ConvertTo-Json -Compress)"
    }
}

$sw = Find-SettingsWindow $pecoPid
if ($null -eq $sw) { throw "Settings window did not appear within ${OpenWaitMs}ms." }

try {
    $m0 = Measure-Layout $sw
    Write-Output "INITIAL:       $($m0 | ConvertTo-Json -Compress)"
    Assert-Expanded $m0 "INITIAL"

    $btnCond = New-Object System.Windows.Automation.PropertyCondition(
        [System.Windows.Automation.AutomationElement]::AutomationIdProperty,
        "PART_PaneToggleButton"
    )
    $hamburger = $sw.FindFirst([System.Windows.Automation.TreeScope]::Descendants, $btnCond)
    if ($null -eq $hamburger) { throw "PART_PaneToggleButton not found." }
    $inv = $hamburger.GetCurrentPattern([System.Windows.Automation.InvokePattern]::Pattern)

    $inv.Invoke()
    Start-Sleep -Milliseconds $ToggleWaitMs
    $m1 = Measure-Layout $sw
    Write-Output "AFTER_CLICK_1: $($m1 | ConvertTo-Json -Compress)"
    Assert-Collapsed $m1 "AFTER_CLICK_1"

    $inv.Invoke()
    Start-Sleep -Milliseconds $ToggleWaitMs
    $m2 = Measure-Layout $sw
    Write-Output "AFTER_CLICK_2: $($m2 | ConvertTo-Json -Compress)"
    Assert-Expanded $m2 "AFTER_CLICK_2"

    Write-Output "PASS: Settings NavigationView layout verified across INITIAL -> COLLAPSED -> EXPANDED."
}
finally {
    if (-not $KeepOpen -and $null -ne $sw) {
        try {
            $wp = $sw.GetCurrentPattern([System.Windows.Automation.WindowPattern]::Pattern)
            $wp.Close()
        } catch {}
    }
}
