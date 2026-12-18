param([Parameter(Mandatory=$true)][string]$OutputDirectory)
$ErrorActionPreference = 'Stop'
$framework = Join-Path $env:WINDIR 'Microsoft.NET\Framework64\v4.0.30319'
$source = Split-Path -Parent $PSScriptRoot
$files = Get-ChildItem -LiteralPath $source -Filter '*.cs' | Select-Object -ExpandProperty FullName
$references = @('System.Web.Extensions.dll', 'System.Xaml.dll', 'System.Xml.Linq.dll',
    "$framework\WPF\WindowsBase.dll", "$framework\WPF\PresentationCore.dll", "$framework\WPF\PresentationFramework.dll")
$flags = $references | ForEach-Object { "/reference:$_" }
New-Item -ItemType Directory -Path $OutputDirectory -Force | Out-Null
Push-Location $OutputDirectory
try {
    & "$framework\csc.exe" /nologo /target:exe /main:SelfEcho.WindowTests /warnaserror+ /codepage:65001 /out:WindowTests.exe "/resource:$source\Glass.xaml,Glass.xaml" $flags $files "$PSScriptRoot\WindowTests.cs"
    if ($LASTEXITCODE) { throw 'Window tests did not compile.' }
    & .\WindowTests.exe
    if ($LASTEXITCODE) { throw 'Native window checks failed.' }

    # Exercise the GUI subsystem and inherited pipes without opening a device or the user's data.
    & "$framework\csc.exe" /nologo /target:winexe /warnaserror+ /codepage:65001 /out:PipeFixture.exe "/win32manifest:$source\app.manifest" "/resource:$source\Glass.xaml,Glass.xaml" $flags $files
    if ($LASTEXITCODE) { throw 'Window pipe fixture did not compile.' }
    $start = New-Object System.Diagnostics.ProcessStartInfo
    $start.FileName = (Resolve-Path -LiteralPath .\PipeFixture.exe).Path
    $start.UseShellExecute = $false
    $start.RedirectStandardInput = $true
    $start.RedirectStandardOutput = $true
    $child = [System.Diagnostics.Process]::Start($start)
    try {
        $child.StandardInput.WriteLine('{"kind":"start","phase":{"kind":"ready","paused":false}}')
        $child.StandardInput.Flush()
        $seen = @{}
        for ($i = 0; $i -lt 15; $i++) {
            $line = $child.StandardOutput.ReadLineAsync()
            if (!$line.Wait(10000) -or !$line.Result) { throw 'No response from the window.' }
            $request = ConvertFrom-Json -InputObject $line.Result
            $seen[$request.command] = $request.args
            if ($request.command -eq 'messages') { break }
        }
        if (!$seen['handle'].hwnd -or $seen['messages'].conversation.kind -ne 'all') {
            throw 'Missing window handle or initial conversation.'
        }
        $child.StandardInput.Close()
        if (!$child.WaitForExit(10000) -or $child.ExitCode -ne 0) { throw 'The window did not exit cleanly on disconnect.' }
        Write-Output 'PASS GUI process startup, message request and host disconnect'
    } finally {
        if (!$child.HasExited) { $child.Kill(); $child.WaitForExit() }
        $child.Dispose()
    }
} finally {
    Pop-Location
}
