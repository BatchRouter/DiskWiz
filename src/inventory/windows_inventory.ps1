$ErrorActionPreference = 'Stop'
$WarningPreference = 'SilentlyContinue'
[Console]::OutputEncoding = [System.Text.UTF8Encoding]::new($false)

$diskRows = [System.Collections.Generic.List[object]]::new()
$warnings = [System.Collections.Generic.List[string]]::new()
$disks = @(Get-Disk)

# DeviceId and disk number are not interchangeable. Use a unique match in
# both lists, with consistent size and bus. Never export the matching keys.
$physicalDisks = @()
try {
    $physicalDisks = @(Get-PhysicalDisk -ErrorAction Stop)
} catch {
    # Media classification is optional, e.g. on restricted storage providers.
}
$encrypted = @{}
try {
    $volumes = @(Get-CimInstance -Namespace root/CIMV2/Security/MicrosoftVolumeEncryption -ClassName Win32_EncryptableVolume -ErrorAction Stop)
    foreach ($volume in $volumes) {
        if ($volume.DeviceID -and ($volume.ProtectionStatus -eq 1 -or $volume.ConversionStatus -in @(1, 2, 3, 4, 5))) {
            $encrypted[$volume.DeviceID] = $true
        }
    }
} catch {
    # The BitLocker provider is optional and may require administrator access.
}
foreach ($disk in $disks) {
    $id = "disk-$($disk.Number)"
    $model = ([string]$disk.Model).Trim()
    $bus = ([string]$disk.BusType).Trim()
    $mediaType = $null
    if (![string]::IsNullOrWhiteSpace($disk.UniqueId) -and @($disks | Where-Object UniqueId -eq $disk.UniqueId).Count -eq 1) {
        $physical = @($physicalDisks | Where-Object UniqueId -eq $disk.UniqueId)
        if ($physical.Count -eq 1 -and $physical[0].Size -eq $disk.Size -and [string]$physical[0].BusType -eq $bus) {
            if (!$model) { $model = ([string]$physical[0].Model).Trim() }
            if ([string]$physical[0].MediaType -in @('SSD', 'HDD', 'SCM')) {
                $mediaType = [string]$physical[0].MediaType
            }
        }
    }
    $kind = switch ([string]$disk.PartitionStyle) {
        'GPT' { 'gpt' }
        'MBR' { 'mbr' }
        default { 'unknown' }
    }
    # Keep decoding MBR entries even if the layout becomes unknown below.
    $isMbr = $kind -eq 'mbr'
    $locked = [bool]($disk.IsReadOnly -or $disk.IsOffline)
    if ($locked) { $warnings.Add("$id is offline or write protected.") }
    $partitionRows = [System.Collections.Generic.List[object]]::new()
    if ($null -eq $disk.NumberOfPartitions -or [uint32]$disk.NumberOfPartitions -gt 0) {
        try {
            $parts = @(Get-Partition -Disk $disk)
            if ($null -eq $disk.NumberOfPartitions -or $parts.Count -ne $disk.NumberOfPartitions) {
                $locked = $true
                $kind = 'unknown'
                $warnings.Add("Partition inventory is incomplete for $id.")
            }
            foreach ($part in $parts) {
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
                if ($isMbr) {
                    $safeDataType = $mbrType -in @(1, 4, 6, 7, 11, 12, 14, 131)
                    if ($mbrType -in @(5, 15, 133)) {
                        $locked = $true
                        $kind = 'unknown'
                        $warnings.Add("$id has an extended MBR partition. Free space cannot be determined.")
                        # The container covers its logical partitions, which would read as an overlap.
                        continue
                    }
                }
                $blocked = $part.IsBoot -or $part.IsSystem -or $part.IsOffline -or $part.IsReadOnly -or $part.IsShadowCopy
                $reason = if ($part.IsBoot) {
                    'Windows is running from this partition.'
                } elseif ($part.IsSystem) {
                    'Windows uses this partition for startup.'
                } elseif ($part.IsShadowCopy) {
                    'Windows reports a shadow copy.'
                } elseif ($type -eq 'c12a7328-f81f-11d2-ba4b-00a0c93ec93b' -or $mbrType -eq 239) {
                    'EFI system partition for computer startup.'
                } elseif ($type -eq 'e3c9e316-0b5c-4db8-817d-f92df00215ae') {
                    'Windows reserves this partition for disk management.'
                } elseif ($type -eq 'de94bba4-06d1-4d40-a16a-bfd50179d6ac' -or $mbrType -eq 39) {
                    'Windows recovery partition.'
                } elseif ($part.IsActive -or $type -eq '21686148-6449-6e6f-744e-656564454649') {
                    'Marked for BIOS startup.'
                } elseif ($type -eq 'ca7d7ccb-63ed-4c53-861c-1742536059cc') {
                    'Encrypted Linux partition (LUKS).'
                } elseif ($part.AccessPaths | Where-Object { $_ -and $encrypted[$_] }) {
                    'BitLocker encryption is in use.'
                } elseif ($part.IsOffline) {
                    'Windows reports this partition is offline.'
                } elseif ($part.IsReadOnly) {
                    'Windows reports this partition is read-only.'
                } elseif ($part.IsHidden) {
                    'Windows hides this partition.'
                } elseif (!$safeDataType) {
                    'This partition has a special or unrecognized type.'
                } elseif ($points.Count -gt 0) {
                    "Mounted at $($points[0])."
                } else {
                    # Windows PowerShell 5 serializes an empty pipeline as {}.
                    $null
                }
                $partitionRows.Add([ordered]@{
                    id = "$id-partition-$($part.PartitionNumber)"
                    partition_token = Get-DiskWizPartitionToken $part
                    write_blocked = [bool]$blocked
                    name = $label
                    start_bytes = [uint64]$part.Offset
                    size_bytes = [uint64]$part.Size
                    filesystem = if ($filesystem) { [string]$filesystem } else { $null }
                    mount_points = @($points)
                    protected = [bool]$reason
                    protection_reason = $reason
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
        device_token = if (@($disks | Where-Object UniqueId -eq $disk.UniqueId).Count -eq 1) {
            Get-DiskWizToken $disk
        } else { $null }
        name = if ($disk.FriendlyName) { [string]$disk.FriendlyName } else { $id }
        model = if ($model) { $model } else { $null }
        media_type = $mediaType
        bus = if ($bus -and $bus -ne 'Unknown') { $bus } else { $null }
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
