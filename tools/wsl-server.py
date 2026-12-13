#!/usr/bin/env python3
"""Run inside WSL as root. The parent keeps stdin open for the lifetime of the test."""
import os
from pathlib import Path
import pwd
import secrets
import shlex
import shutil
import subprocess as sp
import sys
import tempfile
import time


def run(*args):
    sp.run(args, check=True, stdin=sp.DEVNULL, stdout=sys.stderr)


def main():
    motion = sys.argv[-1] == '--motion'
    if motion:
        sys.argv.pop()
    port = int(sys.argv[1])
    public_key = Path(sys.argv[2]).read_text(encoding='utf-8').split()
    assert public_key[0] == 'ssh-ed25519' and 1024 < port <= 65535
    name = 'rth' + secrets.token_hex(4)
    for cmd in ('sshd', 'ssh-keygen', 'vim', 'tmux', 'htop', 'pkill'):
        if not shutil.which(cmd):
            raise RuntimeError('Missing program: ' + cmd)
    Path('/run/sshd').mkdir(mode=0o755, exist_ok=True)
    with tempfile.TemporaryDirectory(prefix='rusth-wsl-') as temp:
        base = Path(temp)
        base.chmod(0o711)
        home = base / 'home'
        key = base / 'host'
        run('ssh-keygen', '-q', '-t', 'ed25519', '-N', '', '-f', key)
        fingerprint = sp.check_output(['ssh-keygen', '-lf', key], text=True).split()[1]
        run('useradd', '--system', '--no-create-home', '--home-dir', home, '--shell', '/bin/bash', '--password', '*', '--no-log-init', name)
        server = None
        try:
            user = pwd.getpwnam(name)
            (home / '.ssh').mkdir(parents=True, mode=0o700)
            auth = home / '.ssh/authorized_keys'
            auth.write_text(' '.join(public_key[:2]) + '\n', encoding='utf-8')
            auth.chmod(0o600)
            (home / 'demo').mkdir()
            (home / 'demo/中文 目录').mkdir()
            (home / 'demo/欢迎.txt').write_text('Rusth GPUI • OpenSSH on Ubuntu WSL 2\n', encoding='utf-8')
            (home / 'demo/hello.py').write_text('print("Hello, Rusth!")\n', encoding='utf-8')
            (home / '.bash_profile').write_text(r'''export LANG=C.UTF-8 LC_ALL=C.UTF-8 COLORTERM=truecolor HISTFILE=/dev/null
export PS1='\[\033[1;32m\]rusth@ubuntu\[\033[0m\]:\[\033[1;34m\]\w\[\033[0m\]$ '
export PATH="$HOME/bin:/usr/bin:/bin"
''', encoding='utf-8')
            if len(sys.argv) == 5:
                bindir = home / 'bin'
                bindir.mkdir()
                if shutil.which("fdfind"):
                    (bindir / "fd").symlink_to("/usr/bin/fdfind")
                shutil.copyfile(sys.argv[3], bindir / 'node')
                (bindir / 'node').chmod(0o755)
                cli = shlex.quote(sys.argv[4])
                (bindir / 'pi').write_text('#!/bin/bash\nexec node ' + cli + ' --offline --no-tools --no-session --no-extensions --no-mcp --no-skills --no-context-files "$@"\n', encoding='utf-8')
                (bindir / 'pi').chmod(0o755)
            for p in [home, *home.rglob('*')]:
                os.chown(p, user.pw_uid, user.pw_gid, follow_symlinks=False)
            subsystem = 'internal-sftp'
            if motion:
                # Slow only this test account's SFTP pipes. No changes to WSL networking.
                if not shutil.which('pv') or not Path('/usr/lib/openssh/sftp-server').is_file():
                    raise RuntimeError('The motion check requires pv and openssh-sftp-server')
                wrapper = base / 'sftp-limited'
                wrapper.write_text('#!/bin/sh\n/usr/bin/pv -q -L 240k | /usr/lib/openssh/sftp-server | /usr/bin/pv -q -L 240k\n', encoding='utf-8')
                wrapper.chmod(0o755)
                subsystem = str(wrapper)
            config = base / 'sshd_config'
            config.write_text(f'''ListenAddress 127.0.0.1
Port {port}
PidFile {base}/pid
HostKey {key}
AllowUsers {name}
AuthenticationMethods publickey
PubkeyAuthentication yes
PasswordAuthentication no
KbdInteractiveAuthentication no
UsePAM no
PermitRootLogin no
DisableForwarding yes
PrintMotd no
PrintLastLog no
Subsystem sftp {subsystem}
''', encoding='utf-8')
            run('/usr/sbin/sshd', '-t', '-f', config)
            server = sp.Popen(['/usr/sbin/sshd', '-D', '-e', '-f', config], stdin=sp.DEVNULL, stdout=sys.stderr)
            time.sleep(.25)
            assert server.poll() is None
            print(name, home, fingerprint, flush=True)
            sys.stdin.buffer.read(1)
        finally:
            if server is not None and server.poll() is None:
                server.terminate()
                server.wait(timeout=5)
            if pwd.getpwnam(name).pw_dir == str(home):
                for sig in ('TERM', 'KILL'):
                    sp.run(['pkill', '-' + sig, '-u', name], check=False)
                    time.sleep(.25)
                run('userdel', name)
            print('WSL test account and listener removed', file=sys.stderr)


if __name__ == '__main__':
    main()
