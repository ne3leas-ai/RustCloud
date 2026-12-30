$ErrorActionPreference = "Stop"
Set-Location $PSScriptRoot

$candidates = @(
  "C:\Program Files (x86)\NSIS\makensis.exe",
  "C:\Program Files\NSIS\makensis.exe"
)
$makensis = $candidates | Where-Object { Test-Path $_ } | Select-Object -First 1
if (-not $makensis) {
  $cmd = Get-Command makensis.exe -ErrorAction SilentlyContinue
  if ($cmd) { $makensis = $cmd.Source }
}
if (-not $makensis) {
  throw "NSIS (makensis.exe) не найден. Установите NSIS или используйте GitHub Actions (.github/workflows/release.yml)."
}

& $makensis "installer\RustCloud.nsi"
if ($LASTEXITCODE -ne 0) {
  throw "Ошибка сборки установщика NSIS (код $LASTEXITCODE)"
}
Get-Item "target\release\RustCloud-Setup-*-x64.exe" | ForEach-Object {
  $mb = [math]::Round($_.Length / 1MB, 2)
  Write-Host "Установщик готов: $($_.FullName) ($mb МБ)" -ForegroundColor Green
}
