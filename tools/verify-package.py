"""Check release names, checksums, archive contents and common local path leaks."""
from hashlib import sha256
from pathlib import Path
import sys
from zipfile import ZipFile


def verify(folder):
    base = f'Rusth-{folder.name.removeprefix("v")}-windows-x64'
    archive, setup = folder / f'{base}.zip', folder / f'{base}-Setup.exe'
    checksums = folder / 'SHA256SUMS.txt'
    if set(folder.iterdir()) != {archive, setup, checksums}:
        raise ValueError('Unexpected or missing release files')
    expected = [f'{sha256(p.read_bytes()).hexdigest()}  {p.name}' for p in (archive, setup)]
    if checksums.read_text(encoding='utf-8').splitlines() != expected:
        raise ValueError('SHA256SUMS.txt mismatch')
    with ZipFile(archive) as z:
        sources = ['target/release/rusth.exe', 'target/release/rusth-mcp.exe', 'docs/usage.md', 'LICENSE', 'target/THIRD-PARTY-NOTICES.txt']
        if sorted(z.namelist()) != sorted(Path(src).name for src in sources):
            raise ValueError('Unexpected ZIP contents')
        for src in map(Path, sources):
            data = z.read(src.name)
            if data != src.read_bytes():
                raise ValueError(f'ZIP payload mismatch for {src.name}')
            for root in (Path.home(), Path.cwd()):
                for prefix in (str(root), root.as_posix()):
                    for encoding in ('utf-8', 'utf-16le'):
                        if prefix.encode(encoding).lower() in data.lower():
                            raise ValueError(f'Local path in {src.name}')
    print('Verified release files:', folder)
    print('\n'.join(expected))


if __name__ == '__main__':
    verify(Path(sys.argv[1]))
