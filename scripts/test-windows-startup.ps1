# Smoke-test the shipped frontend and native database together on a fresh Windows CI runner.
param([string]$Executable = "$PSScriptRoot/../src-tauri/target/release/dictation-hud.exe")
$ErrorActionPreference = 'Stop'
if ($env:GITHUB_ACTIONS -ne 'true' -or (Get-Process dictation-hud -ErrorAction SilentlyContinue)) {
  throw 'Run on an isolated Windows Actions runner with no running Dictation HUD instance.'
}
Add-Type -AssemblyName UIAutomationClient
Add-Type -AssemblyName UIAutomationTypes
$exe = Resolve-Path -LiteralPath $Executable
$app = Start-Process -FilePath $exe -PassThru
try {
  $ui = [Windows.Automation.AutomationElement]
  $scope = [Windows.Automation.TreeScope]
  $desktop = $ui::RootElement
  $owner = [Windows.Automation.PropertyCondition]::new($ui::ProcessIdProperty, $app.Id)
  $title = [Windows.Automation.PropertyCondition]::new($ui::NameProperty, 'Dictation HUD')
  $main = [Windows.Automation.AndCondition]::new($owner, $title)
  $deadline = [DateTime]::UtcNow.AddSeconds(60)
  do {
    if ($app.HasExited) { throw "App exited during startup ($($app.ExitCode))" }
    $window = $desktop.FindFirst($scope::Children, $main)
    if ($window) {
      $nodes = $window.FindAll($scope::Descendants, [Windows.Automation.Condition]::TrueCondition)
      $names = @($nodes | ForEach-Object { $_.Current.Name })
      if ($names -match 'state not managed') { throw 'A first-load command ran before native state was registered.' }
      if ($names -contains 'Pause and continue' -and $names -contains 'No dictations yet') {
        Write-Output 'Drafts and History loaded on the first launch of the release executable.'
        return
      }
    }
    Start-Sleep -Milliseconds 250
  } while ([DateTime]::UtcNow -lt $deadline)
  throw 'The release executable did not show its initial History and drafts view.'
} finally {
  if (-not $app.HasExited) { $app.Kill(); $app.WaitForExit() }
}
