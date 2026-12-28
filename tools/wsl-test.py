"""Launch a real localhost OpenSSH server in WSL and exercise the Windows GPUI app."""
import argparse
import json
import os
from pathlib import Path
import socket
import subprocess as sp
import tempfile
import time
import uuid

ROOT = Path(__file__).resolve().parents[1]
os.chdir(ROOT)
parser = argparse.ArgumentParser()
parser.add_argument('--distro', default='Ubuntu')
parser.add_argument('--pi-cli', type=Path, help='pi-coding-agent dist/bundle/cli.js')
parser.add_argument('--node', type=Path, default=ROOT/'target/wsl-deps/package/bin/node')
parser.add_argument('--probe', action='store_true')
parser.add_argument('--completion', choices=['auto', 'detect'], help='Test predictions in a real interactive shell')
parser.add_argument('--zsh', metavar='WSL_PATH', help='Run --completion with this Zsh executable inside WSL')
parser.add_argument('--agent', action='store_true', help='Exercise the stdio MCP bridge and a dedicated PTY')
parser.add_argument('--bridge', type=Path, default=ROOT/'target/debug/rusth-mcp.exe',
                    help='Use an already built bridge for --agent, for example the release binary')
parser.add_argument('--motion', action='store_true', help='Rate-limit private SFTP using pv and verify rendered transfer frames')
args = parser.parse_args()
if args.zsh and not args.completion:
    parser.error('--zsh requires --completion')
if args.completion and (args.probe or args.agent or args.motion or args.pi_cli):
    parser.error('--completion runs independently of other trials')
wsl = ['wsl.exe', '-d', args.distro, '-u', 'root', '--exec']


def check_agent(profile):
    # The bridge never sees the test account or SSH options.
    for _ in range(220):
        if (profile/'mcp-ready').exists():
            break
        time.sleep(.08)
    env = dict(os.environ, RUSTH_PROFILE=str(profile))
    env.pop('RUSTH_MCP_KEY', None)
    with sp.Popen([args.bridge], stdin=sp.PIPE, stdout=sp.PIPE,
                  encoding='utf-8', env=env) as mcp:
        def rpc(method, **params):
            mcp.stdin.write(json.dumps(dict(jsonrpc='2.0', id=1, method=method, params=params))+'\n')
            mcp.stdin.flush()
            return json.loads(mcp.stdout.readline())['result']

        def call(name, **arguments):
            result = rpc('tools/call', name='rusth_'+name, arguments=arguments)
            return json.loads(result['content'][0]['text'])

        def wait(name, state, **arguments):
            for _ in range(100):
                reply = call(name, **arguments)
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
        assert len(rpc('tools/list')['tools']) == 17
        await_ui('mcp-ready')
        assert not call('list_connections')['connections']
        assert 'error' in call('request_access', connection='unknown', purpose='测试')
        assert call('request_access', connection='WSL Ubuntu', purpose='拒绝测试')['state'] == 'pending_approval'
        assert 'error' in call('execute', command='echo denied')
        assert 'error' in call('read_file', path='/etc/hostname')
        wait('status', 'denied')
        access = call('request_access', connection=' ubun ', purpose='运行项目测试')
        assert set(access) == {'state','pairing_id','session_id'} and access['state'] == 'pending_approval'
        assert 'error' in call('execute', command='echo denied')
        wait('status', 'ready')
        await_ui('automation-ready')
        assert call('request_access', connection='UBUN', purpose='复用申请')['session_id'] == access['session_id']
        assert {c['name'] for c in call('list_connections')['connections']} == {'WSL Ubuntu','WSL Backup'}
        assert call('execute', command='echo ACCESS-OK')['output'] == 'ACCESS-OK\n'
        home = call('execute', command='pwd')['output'].strip()
        assert home.startswith('/tmp/rusth-wsl-')
        demo = home + '/demo'
        assert '欢迎.txt' in {item['name'] for item in call('list_directory', path=demo)['entries']}
        assert call('file_info', path=demo+'/hello.py')['size'] > 0
        script = "name='中文'\r\nprintf '%s\\n' \"$name\"\nfalse"
        result = call('execute_script', script=script)
        assert result['output'] == '中文\n' and result['exit_code'] == 1, result
        result = call('execute_script', script="python3 -c 'print(\"abcdef\" * 12000)'")
        if result['state'] == 'running':
            result = wait('status', 'ready')
        assert result['truncated'], result['state']
        output = ''
        offset = 0
        while offset is not None:
            page = call('get_output', offset=offset, command_id=result['command_id'])
            output += page['output']
            offset = page['next_offset']
        assert output == 'abcdef'*12000 + '\n', len(output)
        send = profile/'send'
        receive = profile/'receive'
        send.mkdir()
        receive.mkdir()
        payload = (profile/'数据 sample.bin').read_bytes()
        (send/'payload.bin').write_bytes(payload)
        (send/'folder').mkdir()
        (send/'folder'/'nested.txt').write_text('nested', encoding='utf-8')
        job = call('upload_directory', local_path=str(send), path=home+'/deploy')
        assert job['state'] == 'uploading', job
        result = wait('transfer_status','uploaded',transfer_id=job['transfer_id'])
        assert result['file_count'] == 2 and result['transferred'] == len(payload)+6, result
        assert call('read_file', path=home+'/deploy/folder/nested.txt')['content'] == 'nested'
        job = call('download_file', path=home+'/deploy/payload.bin', local_path=str(receive/'copy.bin'))
        assert job['state'] == 'downloading', job
        wait('transfer_status','downloaded',transfer_id=job['transfer_id'])
        assert (receive/'copy.bin').read_bytes() == payload
        job = call('upload_file',local_path=str(send/'payload.bin'),path=home+'/another.bin')
        assert job['state'] == 'uploading', job
        wait('transfer_status','uploaded',transfer_id=job['transfer_id'])
        # Automation can use the download location as an upload source and vice versa.
        job = call('upload_file',local_path=str(receive/'copy.bin'),path=home+'/from-copy.bin')
        assert job['state'] == 'uploading', job
        wait('transfer_status','uploaded',transfer_id=job['transfer_id'])
        job = call('download_file',path=home+'/from-copy.bin',local_path=str(send/'roundtrip.bin'))
        assert job['state'] == 'downloading', job
        wait('transfer_status','downloaded',transfer_id=job['transfer_id'])
        assert (send/'roundtrip.bin').read_bytes() == payload
        # The test account cannot write in the root-owned directory above its home.
        denied = home.rsplit('/', 1)[0] + '/denied.bin'
        job = call('upload_file', local_path=str(receive/'copy.bin'), path=denied)
        assert job['state'] == 'uploading', job
        assert wait('transfer_status', 'failed', transfer_id=job['transfer_id'])['error']
        job = call('upload_file', local_path=str(send/'missing.bin'), path=home+'/missing.bin')
        assert job['state'] == 'uploading', job
        assert wait('transfer_status', 'failed', transfer_id=job['transfer_id'])['error']
        path = '/tmp/rusth-' + uuid.uuid4().hex
        assert call('upload_file', path=path, content='你好')['bytes'] == 6
        assert 'error' in call('upload_file', path=path, content='replacement')
        assert call('read_file', path=path)['content'] == '你好'
        assert call('upload_file', path=path, content='AP8=', encoding='base64', overwrite=True)['bytes'] == 2
        assert call('read_file', path=path)['content'] == 'AP8='
        assert call('execute', command='rm -- ' + path)['exit_code'] == 0
        # An unrelated MCP connection must not inherit or cancel the approved terminal.
        other = json.dumps(dict(jsonrpc='2.0', id=1, method='tools/call', params=dict(name='rusth_connect', arguments={})))
        result = sp.run([args.bridge], input=other+'\n', encoding='utf-8', capture_output=True,
                        env=dict(os.environ, RUSTH_PROFILE=str(profile)), check=True, timeout=8)
        assert json.loads(result.stdout)['result']['isError']
        listing = json.dumps(dict(jsonrpc='2.0', id=1, method='tools/call', params=dict(name='rusth_list_connections', arguments={})))
        result = sp.run([args.bridge], input=listing+'\n', encoding='utf-8', capture_output=True,
                        env=dict(os.environ, RUSTH_PROFILE=str(profile)), check=True, timeout=8)
        shared = json.loads(json.loads(result.stdout)['result']['content'][0]['text'])['connections']
        assert {c['name'] for c in shared if c['auto_connect']} == {'WSL Ubuntu', 'WSL Backup'}
        assert call('status')['state'] == 'ready'
        backup = call('request_access', connection='WSL Backup', purpose='并行测试')
        assert backup['state']=='connecting', backup
        secondary = backup['session_id']
        assert secondary != access['session_id']
        wait('status','ready',session_id=secondary)
        assert call('status')['code']=='session_required'
        assert call('execute', session_id=secondary,command='echo SECOND')['output']=='SECOND\n'
        assert call('status', session_id=access['session_id'])['output'] != 'SECOND\n'
        assert call('release',session_id=secondary)['state']=='released'
        assert call('release')['state'] == 'released'
        (profile/'automated').touch()
        await_ui('manual-ready')
        direct = call('request_access',connection='WSL Ubuntu',purpose='手动指定的终端')
        assert direct['state'] == 'pending_approval', direct
        (profile/'manual-pair').write_text(direct['pairing_id'], encoding='utf-8')
        wait('status','ready')
        # Unchecked hosts still require local file approval.
        job = call('upload_file',local_path=str(receive/'copy.bin'),path=home+'/outside.bin')
        assert job['state'] == 'pending_approval', job
        assert not call('status')['can_release']
        assert call('execute',command='echo blocked')['code'] == 'transfer_busy'
        assert call('release')['code'] == 'transfer_busy'
        assert call('cancel_transfer',transfer_id=job['transfer_id'])['cancel_requested']
        wait('transfer_status','cancelled',transfer_id=job['transfer_id'])
        wait('status','ready')
        # A single approval for this task covers siblings only in this direction.
        task = profile/'task'
        task.mkdir()
        (task/'one.txt').write_text('first', encoding='utf-8')
        (task/'two.txt').write_text('second', encoding='utf-8')
        time.sleep(.6)
        (profile/'check-folder').touch()
        job = call('upload_file',local_path=str(task/'one.txt'),path=home+'/one.txt')
        assert job['state']=='pending_approval', job
        wait('transfer_status','uploaded',transfer_id=job['transfer_id'])
        job = call('upload_file',local_path=str(task/'two.txt'),path=home+'/two.txt')
        assert job['state']=='uploading', job
        wait('transfer_status','uploaded',transfer_id=job['transfer_id'])
        assert call('read_file',path=home+'/two.txt')['content']=='second'
        assert call('release')['state']=='released'
        (profile/'manual-done').touch()
        await_ui('overwrite-ready')
        access = call('request_access', connection='WSL Ubuntu', purpose='覆盖文件测试')
        assert access['state'] == 'pending_approval', access
        assert 'error' in call('read_file', path=demo+'/hello.py')
        (profile/'overwrite-pair').write_text(access['pairing_id'], encoding='utf-8')
        wait('status', 'ready')
        job = call('upload_file', path=home+'/one.txt', content='changed', overwrite=True)
        assert job['state'] == 'pending_approval', job
        assert call('release',force=True)['state']=='released'
        (profile/'overwrite-done').touch()
        await_ui('agent-waiting.png')
        pairing = wait('connect', 'pending_approval')
        assert set(pairing) == {'state', 'pairing_id','session_id'}
        assert 'error' in call('execute', command='echo denied')
        (profile/'pair').write_text(pairing['pairing_id'], encoding='utf-8')
        wait('status', 'ready')
        assert call('read_file', path=home+'/one.txt')['content']=='first'
        first = call('execute', command='cd demo && cat 欢迎.txt && sleep 2 && false')
        assert first['state'] == 'running', first
        assert call('read_file',path=demo+'/hello.py')['encoding']=='utf8'
        assert 'error' in call('execute', command='echo busy')
        result = wait('status', 'ready')
        assert result['exit_code'] == 1 and result['output'] == 'Rusth GPUI • OpenSSH on Ubuntu WSL 2\n', result
        result = call('execute', command='python3 hello.py')
        assert result['exit_code'] == 0 and result['output'] == 'Hello, Rusth!\n', result
        assert call('execute', command='sleep 20')['state'] == 'running'
        call('interrupt')
        assert wait('status', 'ready')['exit_code'] == 130
        (profile/'pause').touch()
        assert wait('status', 'paused')['state']=='paused'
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
    if args.completion:
        extra.extend(['--completion', args.zsh or '/bin/bash'])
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
                env['RUSTH_WSL_COMPLETION'] = args.completion or ''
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
