# fetch-pdfium.ps1 — download the pinned pdfium build for this machine into
# vendor/pdfium/<platform>/ beside the Libellus executable (ADR-14).
#
# Usage:
#   powershell -NoProfile -ExecutionPolicy Bypass -File native\scripts\fetch-pdfium.ps1
#       [-Url <url>] [-Dest <dir>] [-Platform <tag>]
#
# Pinned release: bblanchon/pdfium-binaries tag chromium/8206
# (PDFium 161.0.8206.0); the URLs are recorded in native/THIRD-PARTY.md.
# No download can be confirmed from the repository, so -Url (or
# LIBELLUS_PDFIUM_URL) overrides the asset URL and -Platform overrides the
# detected platform tag.
#
# -Dest is the directory the executable lives in; the library lands in
# <Dest>\vendor\pdfium\<platform>\. Without -Dest the script uses
# native\target\release, then native\target\debug when an executable is there,
# and otherwise the current directory.
param(
    [string]$Url = "",
    [string]$Dest = "",
    [string]$Platform = ""
)

$ErrorActionPreference = "Stop"
$PinnedTag = "chromium/8206"
$PinnedTagUrl = "chromium%2F8206"

function Fail([string]$Message) {
    [Console]::Error.WriteLine("fetch-pdfium: $Message")
    exit 1
}

if (-not $Platform) {
    $arch = $env:PROCESSOR_ARCHITECTURE
    switch ($arch) {
        "AMD64" { $Platform = "win-x64" }
        "ARM64" { $Platform = "win-arm64" }
        default { Fail "no pinned pdfium asset for PROCESSOR_ARCHITECTURE=$arch; pass -Platform <tag> or -Url <url>." }
    }
}

if ($Platform -notmatch '^win-(x64|arm64)$') {
    Fail "$Platform is not a Windows platform tag this script knows; pass -Url and place the library by hand."
}

if (-not $Dest) {
    $scriptDir = Split-Path -Parent $MyInvocation.MyCommand.Path
    $nativeDir = Split-Path -Parent $scriptDir
    $releaseExe = Join-Path $nativeDir "target\release\libellus-app.exe"
    $debugExe = Join-Path $nativeDir "target\debug\libellus-app.exe"
    if (Test-Path -LiteralPath $releaseExe) {
        $Dest = Join-Path $nativeDir "target\release"
    } elseif (Test-Path -LiteralPath $debugExe) {
        $Dest = Join-Path $nativeDir "target\debug"
    } else {
        $Dest = (Get-Location).Path
    }
}

$targetDir = Join-Path $Dest "vendor\pdfium\$Platform"

if (-not $Url) {
    if ($env:LIBELLUS_PDFIUM_URL) {
        $Url = $env:LIBELLUS_PDFIUM_URL
    } else {
        $Url = "https://github.com/bblanchon/pdfium-binaries/releases/download/$PinnedTagUrl/pdfium-$Platform.tgz"
    }
}

$tmp = Join-Path ([System.IO.Path]::GetTempPath()) ("libellus-pdfium-" + [Guid]::NewGuid().ToString("N"))
New-Item -ItemType Directory -Path $tmp | Out-Null
try {
    $archive = Join-Path $tmp "pdfium.tgz"
    Write-Host "fetch-pdfium: downloading $Url"
    try {
        Invoke-WebRequest -Uri $Url -OutFile $archive -UseBasicParsing
    } catch {
        Fail "download failed for ${Url}: $($_.Exception.Message); nothing was installed."
    }
    if (-not (Test-Path -LiteralPath $archive) -or (Get-Item -LiteralPath $archive).Length -eq 0) {
        Fail "the download was empty; nothing was installed."
    }

    $extract = Join-Path $tmp "extract"
    New-Item -ItemType Directory -Path $extract | Out-Null
    try {
        tar -xzf $archive -C $extract
    } catch {
        Fail "the downloaded archive could not be unpacked; nothing was installed."
    }
    if ($LASTEXITCODE -ne 0) {
        Fail "the downloaded archive could not be unpacked; nothing was installed."
    }

    $found = Get-ChildItem -LiteralPath $extract -Recurse -File -Filter "pdfium.dll" | Select-Object -First 1
    if (-not $found) {
        Fail "pdfium.dll was not in the archive; nothing was installed."
    }

    New-Item -ItemType Directory -Path $targetDir -Force | Out-Null
    $staging = Join-Path $targetDir ".pdfium.dll.partial"
    try {
        Copy-Item -LiteralPath $found.FullName -Destination $staging -Force
        Move-Item -LiteralPath $staging -Destination (Join-Path $targetDir "pdfium.dll") -Force
    } catch {
        if (Test-Path -LiteralPath $staging) { Remove-Item -LiteralPath $staging -Force }
        Fail "could not write into ${targetDir}: $($_.Exception.Message); nothing was installed."
    }

    Write-Host "fetch-pdfium: installed $(Join-Path $targetDir 'pdfium.dll') (pinned $PinnedTag)"
    Write-Host "fetch-pdfium: restart Libellus; it searches vendor/pdfium/$Platform/ beside the executable first."
} finally {
    if (Test-Path -LiteralPath $tmp) {
        Remove-Item -LiteralPath $tmp -Recurse -Force
    }
}
