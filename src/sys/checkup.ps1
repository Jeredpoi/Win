$ErrorActionPreference = 'SilentlyContinue'
$ProgressPreference = 'SilentlyContinue'
[Console]::OutputEncoding = New-Object System.Text.UTF8Encoding $false
function Safe($f) { try { & $f } catch { } }
$since = (Get-Date).AddDays(-30)
function Events($provider, $ids) {
  Get-WinEvent -FilterHashtable @{ LogName = 'System'; ProviderName = $provider; Id = $ids; StartTime = $since } -MaxEvents 500 |
    Group-Object Id | ForEach-Object {
      $last = $_.Group | Sort-Object TimeCreated | Select-Object -Last 1
      @{ id = [int]$_.Name; count = $_.Count; last = $last.TimeCreated.ToString('dd.MM HH:mm') }
    }
}
$cpu = Get-ItemProperty 'HKLM:\HARDWARE\DESCRIPTION\System\CentralProcessor\0'
$rev = $cpu.'Update Revision'
@{
  cpu = "$($cpu.ProcessorNameString)".Trim()
  microcode = $(if ($rev -and $rev.Length -ge 8) { [BitConverter]::ToUInt32($rev, 4) } else { 0 })
  memory = @(Safe { Get-CimInstance Win32_PhysicalMemory | ForEach-Object { @{
    slot = "$($_.DeviceLocator)"; bank = "$($_.BankLabel)"; part = "$($_.PartNumber)".Trim()
    bytes = [uint64]$_.Capacity; rated = [uint32]$_.Speed; now = [uint32]$_.ConfiguredClockSpeed; kind = [uint32]$_.SMBIOSMemoryType } } })
  disks = @(Safe { Get-PhysicalDisk | ForEach-Object {
    $c = $_ | Get-StorageReliabilityCounter
    @{ name = "$($_.FriendlyName)".Trim(); health = "$($_.HealthStatus)"; ssd = ("$($_.MediaType)" -eq 'SSD')
       wear = [uint32]$c.Wear; errors = [uint64]$c.ReadErrorsUncorrected; hours = [uint32]$c.PowerOnHours } } })
  devices = @(Safe { Get-CimInstance Win32_PnPEntity -Filter 'ConfigManagerErrorCode <> 0' | ForEach-Object {
    @{ name = "$($_.Name)"; code = [uint32]$_.ConfigManagerErrorCode } } })
  log = [bool](Safe { (Get-WinEvent -ListLog System).IsEnabled })
  whea = @(Safe { Events 'Microsoft-Windows-WHEA-Logger' @(1, 17, 18, 19, 46, 47) })
  power = @(Safe { Events 'Microsoft-Windows-Kernel-Power' @(41) })
  blue = @(Safe { Events 'Microsoft-Windows-WER-SystemErrorReporting' @(1001) })
  video = @(Safe { Events 'Display' @(4101) })
  drive = @(Safe { Events 'disk' @(7, 51, 153) })
} | ConvertTo-Json -Depth 4 -Compress
