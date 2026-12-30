# Keep the field order fixed for saved drafts and inventory comparisons.
# Never put raw device or volume identifiers in the recovery file.
function Get-DiskWizFingerprint([object[]]$Fields) {
    $sha = [Security.Cryptography.SHA256]::Create()
    try {
        $json = ConvertTo-Json -InputObject $Fields -Compress -Depth 4
        $hash = $sha.ComputeHash([Text.Encoding]::UTF8.GetBytes($json))
        return [BitConverter]::ToString($hash).Replace('-', '').ToLowerInvariant()
    } finally {
        $sha.Dispose()
    }
}

function Get-DiskWizToken($Disk) {
    if ([string]::IsNullOrWhiteSpace($Disk.UniqueId) -or
        [string]::IsNullOrWhiteSpace($Disk.Path)) { return $null }
    Get-DiskWizFingerprint @(
        'disk-v1'
        [string]$Disk.UniqueId
        [string]$Disk.Path
        [string]$Disk.SerialNumber
        [string]$Disk.PartitionStyle
        [string]$Disk.Guid
        [string]$Disk.Signature
        [string]$Disk.BusType
        [uint64]$Disk.Size
        [uint32]$Disk.LogicalSectorSize
    )
}

function Get-DiskWizPartitionToken($Part) {
    # DiskWiz compares size separately as part of the layout.
    Get-DiskWizFingerprint @(
        'partition-v1'
        [string]$Part.DiskId
        [string]$Part.DiskPath
        [uint32]$Part.PartitionNumber
        [uint64]$Part.Offset
        [string]$Part.Guid
        [string]$Part.GptType
        [string]$Part.MbrType
        # Null MBR-only/GPT-only flags must remain distinct from explicit false.
        [string]$Part.IsActive
        [string]$Part.IsBoot
        [string]$Part.IsSystem
        [string]$Part.IsHidden
        [string]$Part.IsOffline
        [string]$Part.IsReadOnly
        [string]$Part.IsShadowCopy
        [string]$Part.DriveLetter
        $Part.AccessPaths | Where-Object { $_ } | Sort-Object
    )
}
