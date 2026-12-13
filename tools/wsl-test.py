"""Launch a real localhost OpenSSH server in WSL and exercise the Windows GPUI app."""
import argparse
import os
from pathlib import Path
import socket
import subprocess as sp
import tempfile
import time

ROOT = Path(__file__).resolve().parents[1]
os.chdir(ROOT)
parser = argparse.ArgumentParser()
parser.add_argument('--distro', default='Ubuntu')
parser.add_argument('--pi-cli', type=Path, help='pi-coding-agent dist/bundle/cli.js')
parser.add_argument('--node', type=Path, default=ROOT/'target/wsl-deps/package/bin/node')
parser.add_argument('--probe', action='store_true')
parser.add_argument('--motion', action='store_true', help='Rate-limit private SFTP using pv and verify rendered transfer frames')
args = parser.parse_args()
wsl = ['wsl.exe', '-d', args.distro, '-u', 'root', '--exec']


def linux_path(p):
    return sp.check_output([*wsl, 'wslpath', '-u', str(p.absolute())], encoding='utf-8').strip()


if args.pi_cli and (not args.pi_cli.is_file() or not args.node.is_file()):
    parser.error('--pi-cli requires the pi bundle and a Linux Node binary (--node)')
if args.probe:
    (ROOT / 'target').mkdir(exist_ok=True)
else:
    sp.run(['cargo', 'build', '--features', 'smoke', '--locked', '--quiet'], check=True)
profile = Path(tempfile.mkdtemp(prefix='wsl-', dir=ROOT/'target'))
print(profile, flush=True)
with socket.socket() as s:
    s.bind(('127.0.0.1', 0))
    port = s.getsockname()[1]
with tempfile.TemporaryDirectory(prefix='keys-', dir=profile) as temp:
    key = Path(temp)/'client'
    sp.run(['ssh-keygen.exe', '-q', '-t', 'ed25519', '-N', '', '-C', 'rusth-test', '-f', str(key)], check=True)
    extra = []
    if args.pi_cli:
        extra = [linux_path(args.node), linux_path(args.pi_cli)]
    if args.motion:
        extra.append('--motion')
    with sp.Popen([*wsl, 'python3', 'tools/wsl-server.py', str(port), linux_path(key.with_suffix('.pub')), *extra],
                  stdin=sp.PIPE, stdout=sp.PIPE, encoding='utf-8') as server:
        try:
            ready = server.stdout.readline().strip()
            if not ready:
                raise RuntimeError('WSL OpenSSH did not start. See the server output above.')
            user, home, fingerprint = ready.split()
            print('OpenSSH', user, home, port, flush=True)
            for retry in range(25):
                try:
                    with socket.create_connection(('127.0.0.1', port), .5) as connection:
                        with connection.makefile('rb') as banner:
                            if b'OpenSSH' not in banner.readline(256):
                                raise ConnectionError('Expected an OpenSSH greeting')
                    break
                except OSError:
                    if retry == 24:
                        raise
                    time.sleep(.2)
            if args.probe:
                sp.run(['ssh.exe', '-F', 'NUL', '-o', 'BatchMode=yes', '-o', 'IdentitiesOnly=yes', '-o', 'StrictHostKeyChecking=accept-new', '-o', 'UserKnownHostsFile='+str(profile/'probe_hosts'), '-i', str(key), '-p', str(port), user+'@127.0.0.1', 'id; pwd; ls demo; tmux -V'], check=True, timeout=15)
            else:
                env = dict(os.environ, RUSTH_PROFILE=str(profile), RUSTH_WSL_PORT=str(port),
                           RUSTH_WSL_USER=user, RUSTH_WSL_HOME=home, RUSTH_WSL_FP=fingerprint,
                           RUSTH_WSL_KEY=str(key), RUSTH_WSL_PI=str(int(bool(args.pi_cli))),
                           RUSTH_WSL_MOTION=str(int(args.motion)))
                env.pop('RUSTH_SMOKE_PORT', None)
                startup = sp.STARTUPINFO()
                startup.dwFlags |= sp.STARTF_USESHOWWINDOW
                startup.wShowWindow = sp.SW_HIDE
                log = profile / 'run.log'
                try:
                    with log.open('w', encoding='utf-8') as stderr:
                        sp.run([str(ROOT / 'target/debug/rusth.exe')], env=env, startupinfo=startup,
                               stderr=stderr, check=True, timeout=135)
                finally:
                    print(log.read_text(encoding='utf-8', errors='replace'), flush=True)
                result = (profile / 'PASSED').read_text(encoding='utf-8').strip()
                print('GPUI + WSL passed:', result, flush=True)
        finally:
            server.stdin.close()
            if server.wait(timeout=12) != 0:
                raise RuntimeError('WSL test service exited with an error')
