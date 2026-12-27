$ErrorActionPreference = 'Stop'
$WarningPreference = 'SilentlyContinue'
[Console]::OutputEncoding = [System.Text.UTF8Encoding]::new($false)

$diskRows = [System.Collections.Generic.List[object]]::new()
$warnings = [System.Collections.Generic.List[string]]::new()
foreach ($disk in @(Get-Disk)) {
    $id = "disk-$($disk.Number)"
    $kind = switch ([string]$disk.PartitionStyle) {
        'GPT' { 'gpt' }
        'MBR' { 'mbr' }
        default { 'unknown' }
    }
    $locked = [bool]($disk.IsReadOnly -or $disk.IsOffline)
    if ($locked) { $warnings.Add("$id is offline or write protected.") }
    $partitionRows = [System.Collections.Generic.List[object]]::new()
    if ([uint32]$disk.NumberOfPartitions -gt 0) {
        try {
            foreach ($part in @(Get-Partition -DiskNumber $disk.Number)) {
                $points = @($part.AccessPaths | Where-Object { $_ -and -not $_.StartsWith('\\?\Volume{') })
                if ($part.DriveLetter -and "$($part.DriveLetter):\" -notin $points) {
                    $points += "$($part.DriveLetter):\"
                }
                $label = $null
                $filesystem = $null
                try {
                    $volume = @($part | Get-Volume -ErrorAction Stop) | Select-Object -First 1
                    $label = $volume.FileSystemLabel
                    $filesystem = $volume.FileSystemType
                } catch {
                    # Some partitions do not have a recognizable volume.
                }
                if (!$label) { $label = [string]$part.Type }
                $type = ([string]$part.GptType).Trim('{}').ToLowerInvariant()
                $safeDataType = $type -in @(
                    'ebd0a0a2-b9e5-4433-87c0-68b6b72699c7',
                    '0fc63daf-8483-4772-8e79-3d69d8477de4'
                )
                $mbrType = [uint16]$part.MbrType
                if ($kind -eq 'mbr') {
                    $safeDataType = $mbrType -in @(1, 4, 6, 7, 11, 12, 14, 131)
                    if ($mbrType -in @(5, 15, 133)) {
                        $locked = $true
                        $warnings.Add("$id contains an unsupported MBR extended layout.")
                        # The container covers its logical partitions, which would read as an overlap.
                        continue
                    }
                }
                $partitionRows.Add([ordered]@{
                    id = "$id-partition-$($part.PartitionNumber)"
                    name = $label
                    start_bytes = [uint64]$part.Offset
                    size_bytes = [uint64]$part.Size
                    filesystem = if ($filesystem) { [string]$filesystem } else { $null }
                    mount_points = @($points)
                    protected = [bool](
                        $part.IsBoot -or $part.IsSystem -or $part.IsHidden -or $part.IsReadOnly -or
                        $part.IsOffline -or $part.IsActive -or !$safeDataType -or $points.Count -gt 0
                    )
                })
            }
        } catch {
            $locked = $true
            $kind = 'unknown'
            $warnings.Add("Partition inventory is incomplete for $id.")
        }
    }
    $diskRows.Add([ordered]@{
        id = $id
        name = if ($disk.FriendlyName) { [string]$disk.FriendlyName } else { $id }
        size_bytes = [uint64]$disk.Size
        logical_sector_size = [uint32]$disk.LogicalSectorSize
        table = $kind
        read_only = $locked
        partitions = $partitionRows.ToArray()
    })
}

[ordered]@{
    disks = $diskRows.ToArray()
    warnings = $warnings.ToArray()
} | ConvertTo-Json -Compress -Depth 7
