"""Build a deduplicated license appendix for the Windows release, without network access."""
import json
from pathlib import Path
import subprocess

ROOT = Path(__file__).resolve().parents[1]
ASSETS = ROOT / 'assets'
TARGET = 'x86_64-pc-windows-msvc'
EXTRA = {('seahash', '4.1.0'): 'SEAHASH-LICENSE', ('taffy', '0.16.1'): 'TAFFY-LICENSE'}


def dependencies():
    metadata = json.loads(subprocess.check_output([
        'cargo', 'metadata', '--locked', '--offline', '--format-version', '1',
        '--filter-platform', TARGET,
    ], cwd=ROOT))
    nodes = {n['id']: n for n in metadata['resolve']['nodes']}
    pending = [metadata['resolve']['root']]
    seen = set()
    while pending:
        item = pending.pop()
        if item in seen:
            continue
        seen.add(item)
        for dep in nodes[item]['deps']:
            if any(d['kind'] is None for d in dep['dep_kinds']):
                pending.append(dep['pkg'])
    for package in metadata['packages']:
        if package['id'] in seen and package['id'] not in metadata['workspace_members']:
            yield package


def license_files(pkg):
    root = Path(pkg['manifest_path']).parent
    files = [f for f in sorted(root.iterdir()) if f.is_file() and f.name.upper().startswith(
        ('LICENSE', 'LICENCE', 'COPYING', 'COPYRIGHT', 'NOTICE', 'UNLICENSE'))]
    key = pkg['name'], pkg['version']
    if key in EXTRA:
        files.append(ASSETS / EXTRA[key])
    if not files and pkg['license'] in ('MIT OR Apache-2.0', 'MIT/Apache-2.0', 'Apache-2.0',
                                        'MIT OR Apache-2.0 OR Zlib', 'Apache-2.0 OR MIT'):
        # A few crates omit a license file but offer the Apache-2.0 option.
        files.append(ASSETS / 'ALACRITTY-LICENSE')
    if not files or not pkg['license']:
        raise ValueError(f'Review missing license for {key}')
    return files


def main():
    texts = {}

    def reference(path):
        text = path.read_text(encoding='utf-8-sig').strip()
        return str(texts.setdefault(text, len(texts) + 1))

    lines = [
        'Rusth | Third-party software notices | Windows x64', '',
        'The numbers in brackets refer to the license texts below.',
        'Components offering Apache-2.0 without a bundled license file use the Apache-2.0 text.',
        'GPUI 0.3.0 and gpui-macros 0.3.0 are modified for stable Rust (scopeguard, strip_prefix).',
        'Rusth adapts the GPUI input example. See THIRD_PARTY.md in the source distribution.',
        'The unmodified MPL-2.0 source of option-ext is available at its download URL below.', '',
        f'Lucide icons | ISC and MIT [{reference(ASSETS / "LUCIDE-LICENSE")}]',
        f'Ayu Dark colors adapted from Zed Industries | MIT [{reference(ASSETS / "AYU-LICENSE")}]',
        f'Gruvbox Dark colors adapted from Zed Industries | MIT [{reference(ASSETS / "GRUVBOX-LICENSE")}]',
        f'GPUI input example | Apache-2.0 [{reference(ASSETS / "GPUI-LICENSE")}]',
    ]
    packages = sorted(dependencies(), key=lambda p: (p['name'], p['version']))
    for pkg in packages:
        name, version = pkg['name'], pkg['version']
        refs = ', '.join(dict.fromkeys(reference(path) for path in license_files(pkg)))
        lines.append(f'{name} {version} | {pkg["license"]} [{refs}]')
        lines.append(f'  https://crates.io/api/v1/crates/{name}/{version}/download')
    for text, index in texts.items():
        lines.extend(['', f'--- [{index}] ---', '', text])
    out = ROOT / 'target' / 'THIRD-PARTY-NOTICES.txt'
    out.parent.mkdir(exist_ok=True)
    out.write_text('\n'.join(lines) + '\n', encoding='utf-8', newline='\n')
    print(f'{len(packages)} packages, {len(texts)} distinct license and notice texts')


if __name__ == '__main__':
    main()
