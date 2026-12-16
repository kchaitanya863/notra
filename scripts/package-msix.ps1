[CmdletBinding()]
param(
    [switch]$ValidateOnly
)

$ErrorActionPreference = 'Stop'

$repositoryRoot = Split-Path -Parent $PSScriptRoot
$releaseDirectory = Join-Path $repositoryRoot 'target\release'
$desktopConfigPath = Join-Path $repositoryRoot 'crates\notra-desktop\tauri.conf.json'
$manifestTemplatePath = Join-Path $repositoryRoot 'crates\notra-desktop\msix\AppxManifest.xml.template'
$executablePath = Join-Path $releaseDirectory 'notra-desktop.exe'
$webViewLoaderPath = Join-Path $releaseDirectory 'WebView2Loader.dll'
$iconPath = Join-Path $repositoryRoot 'crates\notra-desktop\icons\icon.png'

foreach ($requiredPath in @($desktopConfigPath, $manifestTemplatePath, $executablePath, $iconPath)) {
    if (-not (Test-Path -LiteralPath $requiredPath -PathType Leaf)) {
        throw "Required input is missing: $requiredPath. Build the Windows desktop app first."
    }
}

$desktopConfig = Get-Content -LiteralPath $desktopConfigPath -Raw | ConvertFrom-Json
$version = [string]$desktopConfig.version
if ($version -match '^\d+\.\d+\.\d+$') {
    $version = "$version.0"
}
if ($version -notmatch '^\d+\.\d+\.\d+\.\d+$') {
    throw "The desktop version '$($desktopConfig.version)' must have three or four numeric components."
}

$stagingDirectory = Join-Path ([System.IO.Path]::GetTempPath()) "notra-msix-$PID-$([guid]::NewGuid().ToString('N'))"
New-Item -ItemType Directory -Path $stagingDirectory | Out-Null

try {
    Copy-Item -LiteralPath $executablePath -Destination (Join-Path $stagingDirectory 'notra-desktop.exe')
    $buildTarget = $env:CARGO_BUILD_TARGET
    if (-not $buildTarget) {
        $rustcCommand = Get-Command rustc -ErrorAction SilentlyContinue
        if ($rustcCommand) {
            $hostLine = & $rustcCommand.Source -vV | Where-Object { $_ -match '^host: ' }
            if ($hostLine) {
                $buildTarget = $hostLine -replace '^host: ', ''
            }
        }
    }
    if ($buildTarget -and $buildTarget -notmatch '^x86_64-pc-windows-(msvc|gnu)$') {
        throw "The Store package is x64-only; unsupported Rust target: $buildTarget."
    }
    if (Test-Path -LiteralPath $webViewLoaderPath -PathType Leaf) {
        Copy-Item -LiteralPath $webViewLoaderPath -Destination (Join-Path $stagingDirectory 'WebView2Loader.dll')
    }
    elseif ($buildTarget -match 'windows-gnu$') {
        throw 'The GNU Windows build requires WebView2Loader.dll beside the executable.'
    }
    elseif (-not $buildTarget) {
        throw 'Could not determine the Rust build target. Install Rust or set CARGO_BUILD_TARGET before packaging.'
    }

    $assetsDirectory = Join-Path $stagingDirectory 'Assets'
    New-Item -ItemType Directory -Path $assetsDirectory | Out-Null

    Add-Type -AssemblyName System.Drawing
    $sourceIcon = [System.Drawing.Image]::FromFile($iconPath)
    try {
        foreach ($asset in @(
            @{ Name = 'Square44x44Logo.png'; Size = 44 },
            @{ Name = 'Square150x150Logo.png'; Size = 150 },
            @{ Name = 'StoreLogo.png'; Size = 50 }
        )) {
            $bitmap = [System.Drawing.Bitmap]::new(
                $asset.Size,
                $asset.Size,
                [System.Drawing.Imaging.PixelFormat]::Format32bppArgb
            )
            $graphics = [System.Drawing.Graphics]::FromImage($bitmap)
            try {
                $graphics.InterpolationMode = [System.Drawing.Drawing2D.InterpolationMode]::HighQualityBicubic
                $graphics.SmoothingMode = [System.Drawing.Drawing2D.SmoothingMode]::HighQuality
                $graphics.PixelOffsetMode = [System.Drawing.Drawing2D.PixelOffsetMode]::HighQuality
                $graphics.DrawImage($sourceIcon, 0, 0, $asset.Size, $asset.Size)
                $bitmap.Save(
                    (Join-Path $assetsDirectory $asset.Name),
                    [System.Drawing.Imaging.ImageFormat]::Png
                )
            }
            finally {
                $graphics.Dispose()
                $bitmap.Dispose()
            }
        }
    }
    finally {
        $sourceIcon.Dispose()
    }

    $manifest = [System.IO.File]::ReadAllText($manifestTemplatePath).Replace('@@VERSION@@', $version)
    $manifestPath = Join-Path $stagingDirectory 'AppxManifest.xml'
    [System.IO.File]::WriteAllText(
        $manifestPath,
        $manifest,
        [System.Text.UTF8Encoding]::new($false)
    )

    $manifestDocument = [System.Xml.XmlDocument]::new()
    $manifestDocument.Load($manifestPath)
    $identity = $manifestDocument.DocumentElement.SelectSingleNode('*[local-name()="Identity"]')
    if ($identity.GetAttribute('Name') -ne '29156kchaitanya.NotraDesktop' -or
        $identity.GetAttribute('Publisher') -ne 'CN=0EEEEAE3-9651-483C-AB3C-5FC101B8FA52' -or
        $identity.GetAttribute('Version') -ne $version -or
        $identity.GetAttribute('ProcessorArchitecture') -ne 'x64') {
        throw 'The MSIX manifest identity or version does not match the reserved Store product.'
    }

    foreach ($assetName in @('Square44x44Logo.png', 'Square150x150Logo.png', 'StoreLogo.png')) {
        if (-not (Test-Path -LiteralPath (Join-Path $assetsDirectory $assetName) -PathType Leaf)) {
            throw "The required package asset is missing: $assetName"
        }
    }

    if ($ValidateOnly) {
        Write-Output "MSIX inputs and manifest validated for version $version."
        return
    }

    $makeAppxPath = (Get-Command makeappx.exe -ErrorAction SilentlyContinue).Source
    if (-not $makeAppxPath) {
        $windowsKitsBin = Join-Path ${env:ProgramFiles(x86)} 'Windows Kits\10\bin'
        if (Test-Path -LiteralPath $windowsKitsBin -PathType Container) {
            $sdkVersions = Get-ChildItem -LiteralPath $windowsKitsBin -Directory |
                Where-Object { $_.Name -match '^10\.0\.\d+(\.\d+)?$' } |
                Sort-Object { [version]$_.Name } -Descending
            foreach ($sdkVersion in $sdkVersions) {
                $candidate = Join-Path $sdkVersion.FullName 'x64\MakeAppx.exe'
                if (Test-Path -LiteralPath $candidate -PathType Leaf) {
                    $makeAppxPath = $candidate
                    break
                }
            }

            if (-not $makeAppxPath) {
                $candidate = Join-Path $windowsKitsBin '..\App Certification Kit\MakeAppx.exe'
                if (Test-Path -LiteralPath $candidate -PathType Leaf) {
                    $makeAppxPath = (Resolve-Path -LiteralPath $candidate).Path
                }
            }
        }
    }
    if (-not $makeAppxPath) {
        throw 'MakeAppx.exe was not found. Install the Windows 10/11 SDK, or run this packaging step on a Windows SDK-enabled runner.'
    }

    $bundleDirectory = Join-Path $releaseDirectory 'bundle\msix'
    New-Item -ItemType Directory -Path $bundleDirectory -Force | Out-Null
    $packagePath = Join-Path $bundleDirectory "NotraDesktop_${version}_x64.msix"
    & $makeAppxPath pack /o /h SHA256 /d $stagingDirectory /p $packagePath
    if ($LASTEXITCODE -ne 0) {
        throw "MakeAppx failed with exit code $LASTEXITCODE."
    }

    Write-Output "Created unsigned Store package: $packagePath"
}
finally {
    if (Test-Path -LiteralPath $stagingDirectory -PathType Container) {
        Remove-Item -LiteralPath $stagingDirectory -Recurse -Force
    }
}
