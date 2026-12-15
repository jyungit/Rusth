"""Launch a real localhost OpenSSH server in WSL and exercise the Windows GPUI app."""
import argparse
import json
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
parser.add_argument('--agent', action='store_true', help='Exercise the stdio MCP bridge and a dedicated PTY')
parser.add_argument('--motion', action='store_true', help='Rate-limit private SFTP using pv and verify rendered transfer frames')
args = parser.parse_args()
wsl = ['wsl.exe', '-d', args.distro, '-u', 'root', '--exec']


def check_agent(profile):
    # The bridge never sees the test account or SSH options.
    with sp.Popen([ROOT/'target/debug/rusth-mcp.exe'], stdin=sp.PIPE, stdout=sp.PIPE,
                  encoding='utf-8', env=dict(os.environ, RUSTH_PROFILE=str(profile))) as mcp:
        def rpc(method, **params):
            mcp.stdin.write(json.dumps(dict(jsonrpc='2.0', id=1, method=method, params=params))+'\n')
            mcp.stdin.flush()
            return json.loads(mcp.stdout.readline())['result']

        def call(name, **arguments):
            result = rpc('tools/call', name='rusth_'+name, arguments=arguments)
            return json.loads(result['content'][0]['text'])

        def wait(name, state):
            for _ in range(100):
                reply = call(name)
                if reply.get('state') == state:
                    return reply
                time.sleep(.08)
            raise RuntimeError((name, state, reply))

        def await_ui(name):
            for _ in range(200):
                if (profile / name).exists():
                    return
                time.sleep(.08)
            raise RuntimeError('Rusth did not reach ' + name)

        assert rpc('initialize', protocolVersion='2025-06-18', clientInfo={'name':'Codex','version':'test'})['protocolVersion'] == '2025-06-18'
        assert len(rpc('tools/list')['tools']) == 6
        await_ui('mcp-ready')
        assert 'error' in call('request_access', connection='unknown', purpose='测试')
        assert call('request_access', connection='WSL Ubuntu', purpose='拒绝测试')['state'] == 'pending_approval'
        assert 'error' in call('execute', command='echo denied')
        wait('status', 'denied')
        access = call('request_access', connection=' ubun ', purpose='运行项目测试')
        assert set(access) == {'state','pairing_id'} and access['state'] == 'pending_approval'
        assert 'error' in call('execute', command='echo denied')
        wait('status', 'ready')
        assert call('execute', command='echo ACCESS-OK')['output'] == 'ACCESS-OK\n'
        # An unrelated MCP connection must not inherit or cancel the approved terminal.
        other = json.dumps(dict(jsonrpc='2.0', id=1, method='tools/call', params=dict(name='rusth_connect', arguments={})))
        result = sp.run([ROOT/'target/debug/rusth-mcp.exe'], input=other+'\n', encoding='utf-8', capture_output=True,
                        env=dict(os.environ, RUSTH_PROFILE=str(profile)), check=True, timeout=8)
        assert json.loads(result.stdout)['result']['isError']
        assert call('status')['state'] == 'ready'
        assert call('release')['state'] == 'released'
        await_ui('agent-waiting.png')
        pairing = wait('connect', 'pending_approval')
        assert set(pairing) == {'state', 'pairing_id'}
        assert 'error' in call('execute', command='echo denied')
        (profile/'pair').write_text(pairing['pairing_id'], encoding='utf-8')
        wait('status', 'ready')
        first = call('execute', command='cd demo && cat 欢迎.txt && sleep 2 && false')
        assert first['state'] == 'running', first
        assert 'error' in call('execute', command='echo busy')
        result = wait('status', 'ready')
        assert result['exit_code'] == 1 and result['output'] == 'Rusth GPUI • OpenSSH on Ubuntu WSL 2\n', result
        result = call('execute', command='python3 hello.py')
        assert result['exit_code'] == 0 and result['output'] == 'Hello, Rusth!\n', result
        assert call('execute', command='sleep 20')['state'] == 'running'
        call('interrupt')
        assert wait('status', 'ready')['exit_code'] == 130
        (profile/'pause').touch()
        assert wait('status', 'paused') == {'state':'paused'}
        assert 'error' in call('execute', command='echo paused')
        (profile/'take').touch()
        time.sleep(.6)
        assert 'error' in call('status') and 'error' in call('execute', command='echo revoked')
        (profile/'revoked').touch()
        await_ui('agent-manual.png')
        assert call('request_access', connection='0.0.1', purpose='复用终端')['state'] == 'pending_approval'
        wait('status', 'ready')
        assert call('execute', command='echo REUSED-OK')['output'] == 'REUSED-OK\n'
        (profile/'reused').touch()
        time.sleep(.6)
        assert 'error' in call('status')
        assert 'error' in call('request_access', connection='WSL Ubuntu', purpose='关闭后不可操作')
        (profile/'disabled').touch()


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
                           RUSTH_WSL_MOTION=str(int(args.motion)), RUSTH_WSL_AGENT=str(int(args.agent)))
                env.pop('RUSTH_SMOKE_PORT', None)
                startup = sp.STARTUPINFO()
                startup.dwFlags |= sp.STARTF_USESHOWWINDOW
                startup.wShowWindow = sp.SW_HIDE
                log = profile / 'run.log'
                try:
                    with log.open('w', encoding='utf-8') as stderr:
                        with sp.Popen([str(ROOT / 'target/debug/rusth.exe')], env=env, startupinfo=startup,
                                      stderr=stderr) as client:
                            try:
                                if args.agent:
                                    check_agent(profile)
                                if client.wait(timeout=135):
                                    raise RuntimeError('GPUI test failed')
                            finally:
                                if client.poll() is None:
                                    client.kill()
                finally:
                    print(log.read_text(encoding='utf-8', errors='replace'), flush=True)
                result = (profile / 'PASSED').read_text(encoding='utf-8').strip()
                print('GPUI + WSL passed:', result, flush=True)
        finally:
            server.stdin.close()
            if server.wait(timeout=12) != 0:
                raise RuntimeError('WSL test service exited with an error')
