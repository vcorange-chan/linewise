<#
.SYNOPSIS
Copies an Android Cargokit Cargo target cache into a NEW independent target.
.DESCRIPTION
Pass the Cargo target directory (normally build/linewise_ffi/build), not the
project or jniLibs directory. Ordinary copies preserve file modification times.
Use a completed build's cache, not an actively written target directory.
The original Gradle/Cargo build MUST still run and decide what is reusable.
No artifact installation, build skipping, shared writes, hardlinks or deletion.
#>
param(
    [Parameter(Mandatory)][string]$SourceTarget,
    [Parameter(Mandatory)][string]$DestinationTarget
)
$ErrorActionPreference = 'Stop'
function Assert-NoReparseAncestors([string]$Path) {
    $current = $Path
    while ($current) {
        if (Test-Path -LiteralPath $current) {
            if ((Get-Item -LiteralPath $current -Force).Attributes -band [IO.FileAttributes]::ReparsePoint) {
                throw "Linked/junction path is not an independent cache: $current"
            }
        }
        $current = [IO.Path]::GetDirectoryName($current)
    }
}
$source = [IO.Path]::TrimEndingDirectorySeparator([IO.Path]::GetFullPath($SourceTarget))
$destination = [IO.Path]::TrimEndingDirectorySeparator([IO.Path]::GetFullPath($DestinationTarget))
if ($source -eq [IO.Path]::GetPathRoot($source) -or $destination -eq [IO.Path]::GetPathRoot($destination)) {
    throw 'A filesystem root is not a Cargo target directory.'
}
if (!(Test-Path -LiteralPath $source -PathType Container)) { throw 'Source Cargo target directory is missing.' }
if (Test-Path -LiteralPath $destination) { throw 'Destination already exists; refusing to merge or replace a cache.' }
$comparison = [StringComparison]::OrdinalIgnoreCase
if ($source.Equals($destination, $comparison) -or
    $destination.StartsWith($source + [IO.Path]::DirectorySeparatorChar, $comparison) -or
    $source.StartsWith($destination + [IO.Path]::DirectorySeparatorChar, $comparison)) {
    throw 'Source and destination must be disjoint directories.'
}
Assert-NoReparseAncestors $source
Assert-NoReparseAncestors $destination
$excluded = @('build_tool', 'precompiled', 'crate_hash', '.cargo', '.rustup', '.pub-cache', '.gradle')
$pending = [Collections.Generic.Stack[IO.DirectoryInfo]]::new()
$pending.Push([IO.DirectoryInfo]::new($source))
$files = [Collections.Generic.List[IO.FileInfo]]::new()
$skipped = [Collections.Generic.List[string]]::new()
# Inspect first so a linked source tree fails before creating output.
while ($pending.Count) {
    foreach ($entry in $pending.Pop().EnumerateFileSystemInfos()) {
        if ($entry -is [IO.DirectoryInfo] -and $entry.Name -in $excluded) {
            $skipped.Add([IO.Path]::GetRelativePath($source, $entry.FullName))
            continue
        }
        if ($entry.Attributes -band [IO.FileAttributes]::ReparsePoint) { throw "Linked cache entry: $($entry.FullName)" }
        if ($entry -is [IO.DirectoryInfo]) { $pending.Push($entry) } else { $files.Add($entry) }
    }
}
New-Item -ItemType Directory -Path $destination -ErrorAction Stop | Out-Null
$bytes = [long]0
foreach ($file in $files) {
    $relative = [IO.Path]::GetRelativePath($source, $file.FullName)
    $target = [IO.Path]::Combine($destination, $relative)
    [IO.Directory]::CreateDirectory([IO.Path]::GetDirectoryName($target)) | Out-Null
    [IO.File]::Copy($file.FullName, $target, $false)
    [IO.File]::SetLastWriteTimeUtc($target, $file.LastWriteTimeUtc)
    $bytes += $file.Length
}
[ordered]@{
    source_target = $source; destination_target = $destination
    copied_files = $files.Count; copied_bytes = $bytes; skipped_directories = $skipped.ToArray()
    copy_mode = 'ordinary file copy; modification times preserved; original Cargo build still required'
} | ConvertTo-Json -Depth 4
