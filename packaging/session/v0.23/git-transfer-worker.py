#!/usr/local/bin/python3
"""Fixed image worker. The only network route is the per-job pinned TLS tunnel."""
import base64
import hashlib
import json
import os
import pathlib
import resource
import selectors
import signal
import socket
import socketserver
import subprocess
import sys
import threading
import time

ROOT = pathlib.Path('/job')
GIT = '/usr/bin/git'


class Tunnel(socketserver.BaseRequestHandler):
    def handle(self):
        upstream = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
        try:
            upstream.connect('/job/.transport.sock')
            with selectors.DefaultSelector() as selector:
                selector.register(self.request, selectors.EVENT_READ, upstream)
                selector.register(upstream, selectors.EVENT_READ, self.request)
                while True:
                    for key, _ in selector.select(55):
                        data = key.fileobj.recv(65536)
                        if not data:
                            return
                        key.data.sendall(data)
        finally:
            upstream.close()


class Proxy(socketserver.ThreadingTCPServer):
    daemon_threads = True
    allow_reuse_address = False


def measured_bytes():
    total = 0
    count = 0
    for parent, directories, files in os.walk(ROOT, followlinks=False):
        for name in directories + files:
            info = os.lstat(os.path.join(parent, name))
            count += 1
            if count > 200000:
                raise ValueError('repository.too_many_entries')
            if not os.path.islink(os.path.join(parent, name)) and not os.path.isdir(os.path.join(parent, name)):
                total += info.st_size
    return total


def git(args, environment, limit, allow_failure=False):
    command = [GIT, '--no-pager', '--no-replace-objects', '-c', 'core.hooksPath=/dev/null', '-c', 'core.fsmonitor=false',
               '-c', 'core.sharedRepository=group', '-c', 'protocol.allow=never',
               '-c', 'protocol.https.allow=always', '-c', 'credential.helper=',
               '-c', 'http.followRedirects=false', '-c', 'http.proxy=http://127.0.0.1:3128',
               '-c', 'http.sslVerify=true', '-c', 'fetch.fsckObjects=true',
               '-c', 'transfer.fsckObjects=true'] + args
    # Never emit Git stderr: it can contain response headers or credential echoes.
    with subprocess.Popen(command, env=environment, cwd=ROOT, stdin=subprocess.DEVNULL,
                          stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, start_new_session=True) as child:
        deadline = time.monotonic() + 45
        while child.poll() is None:
            if time.monotonic() > deadline or measured_bytes() > limit:
                os.killpg(child.pid, 9)
                child.wait()
                raise ValueError('repository.transfer_limit')
            time.sleep(0.1)
        output = child.stdout.read(8193)
        if len(output) > 8192:
            raise ValueError('repository.transfer_failed')
        if child.returncode:
            if allow_failure:
                return None
            raise ValueError('repository.transfer_failed')
        return output.decode('ascii').strip()


def permissions():
    for parent, directories, _ in os.walk(ROOT, followlinks=False):
        if pathlib.Path(parent) != ROOT:
            os.chmod(parent, 0o2770)
        for name in directories:
            path = pathlib.Path(parent) / name
            if not path.is_symlink():
                os.chmod(path, 0o2770)


def main():
    if not pathlib.Path('/.dockerenv').is_file() or len(sys.argv) != 2 or sys.argv[1] not in ['--clone', '--verify', '--publish', '--probe']:
        raise ValueError('repository.image_only')
    signal.alarm(50)
    raw = sys.stdin.buffer.read(65537)
    if len(raw) > 65536:
        raise ValueError('repository.invalid_request')
    request = json.loads(raw)
    remote, reference, branch, token = (request[k] for k in ['remote_url', 'default_ref', 'branch', 'token'])
    if not remote.startswith('https://') or any(c in remote for c in '@\\\r\n?#'):
        raise ValueError('repository.invalid_remote')
    if not reference.startswith('refs/heads/') or not branch.startswith('zen/'):
        raise ValueError('repository.invalid_ref')
    os.umask(0o007)
    home = pathlib.Path('/tmp/empty-home')
    home.mkdir(mode=0o700)
    templates = pathlib.Path('/tmp/empty-templates')
    templates.mkdir(mode=0o700)
    environment = {'PATH': '/usr/bin:/bin', 'HOME': str(home), 'LANG': 'C.UTF-8',
                   'GIT_CONFIG_NOSYSTEM': '1', 'GIT_CONFIG_GLOBAL': '/dev/null',
                   'GIT_ATTR_NOSYSTEM': '1', 'GIT_TERMINAL_PROMPT': '0', 'GIT_ASKPASS': '/bin/false',
                   'GIT_TEMPLATE_DIR': str(templates), 'NO_PROXY': '', 'no_proxy': '',
                   'GIT_CONFIG_COUNT': '1', 'GIT_CONFIG_KEY_0': 'http.' + remote + '.extraHeader',
                   'GIT_CONFIG_VALUE_0': 'Authorization: Basic ' + base64.b64encode(('oauth2:' + token).encode()).decode()}
    if (ROOT / 'ca.pem').is_file():
        environment['GIT_SSL_CAINFO'] = '/job/ca.pem'
    limit = request['max_bytes']
    resource.setrlimit(resource.RLIMIT_FSIZE, (limit, limit))
    with Proxy(('127.0.0.1', 3128), Tunnel) as proxy:
        threading.Thread(target=proxy.serve_forever, daemon=True).start()
        if sys.argv[1] != '--clone':
            candidate_operation(sys.argv[1], request, environment, limit)
            return
        git(['clone', '--no-local', '--no-checkout', '--branch', reference[len('refs/heads/'):],
             '--', remote, '/job/repository'], environment, limit)
        repo = ROOT / 'repository'
        if (repo / '.git/objects/info/alternates').exists() or (repo / '.git/shallow').exists():
            raise ValueError('repository.shared_or_shallow_denied')
        base = git(['-C', str(repo), 'rev-parse', '--verify', 'HEAD^{commit}'], environment, limit)
        git(['-C', str(repo), 'checkout', '-b', branch, base, '--'], environment, limit)
        # Credentials were transient process configuration; no credential/helper is persisted.
        git(['-C', str(repo), 'config', 'core.hooksPath', '/dev/null'], environment, limit)
        git(['-C', str(repo), 'config', 'core.fsmonitor', 'false'], environment, limit)
        size = measured_bytes()
        if size > limit:
            raise ValueError('workspace.quota_exceeded')
        permissions()
        print(json.dumps({'base_sha': base, 'size': size}))


def candidate_operation(mode, request, environment, limit):
    c = request['candidate']
    remote, branch = request['remote_url'], 'refs/heads/' + request['branch']
    if branch != 'refs/heads/zen/' + c['owner_id'] + '/' + c['session_id'] or branch == request['default_ref'] or branch != c['branch']:
        raise ValueError('repository.target_forbidden')
    def probe():
        output = git(['ls-remote', '--refs', '--', remote, branch], environment, limit)
        if not output:
            return None
        fields = output.split()
        if len(fields) != 2 or fields[1] != branch or len(fields[0]) not in [40, 64] or any(ch not in '0123456789abcdef' for ch in fields[0]):
            raise ValueError('repository.invalid_remote_ref')
        return fields[0]
    if mode == '--probe':
        print(json.dumps({'remote_sha': probe()}))
        return
    bundle = ROOT / 'candidate.bundle'
    if bundle.is_symlink() or bundle.stat().st_size != c['size'] or bundle.stat().st_size > 16 * 1024 * 1024:
        raise ValueError('repository.bundle_changed')
    if hashlib.sha256(bundle.read_bytes()).hexdigest() != c['bundle_hash']:
        raise ValueError('repository.bundle_changed')
    for sha in [c['base_sha'], c['head_sha']]:
        if len(sha) not in [40, 64] or any(ch not in '0123456789abcdef' for ch in sha):
            raise ValueError('repository.invalid_commit')
    repo = ROOT / 'verified'
    git(['init', '--bare', '--object-format=' + ('sha256' if len(c['head_sha']) == 64 else 'sha1'), '--template=/tmp/empty-templates', str(repo)], environment, limit)
    prefix = ['--git-dir=' + str(repo)]
    git(prefix + ['bundle', 'verify', str(bundle)], environment, limit)
    # File transport is enabled only for this fixed, platform-owned bundle path.
    git(prefix + ['-c', 'protocol.file.allow=always', 'fetch', '--no-tags', '--no-recurse-submodules', str(bundle), c['head_sha'] + ':refs/heads/candidate'], environment, limit)
    git(prefix + ['fsck', '--strict', '--no-reflogs'], environment, limit)
    for sha in [c['base_sha'], c['head_sha']]:
        if git(prefix + ['rev-parse', '--verify', sha + '^{commit}'], environment, limit) != sha:
            raise ValueError('repository.invalid_commit')
    git(prefix + ['merge-base', '--is-ancestor', c['base_sha'], c['head_sha']], environment, limit)
    observed = probe()
    if observed is not None and git(prefix + ['merge-base', '--is-ancestor', observed, c['head_sha']], environment, limit, True) is None:
        if mode == '--publish':
            print(json.dumps({'publish_status': 'RemoteConflict'}))
            return
        raise ValueError('repository.non_fast_forward')
    if mode == '--verify':
        count = git(prefix + ['rev-list', '--count', c['base_sha'] + '..' + c['head_sha']], environment, limit)
        diff = git(prefix + ['diff', '--shortstat', '--no-ext-diff', '--no-textconv', '--ignore-submodules=all', c['base_sha'], c['head_sha'], '--'], environment, limit)
        print(json.dumps({'expected_remote_sha': observed, 'summary': count + ' commits; ' + diff}))
        return
    if observed != c['expected_remote_sha']:
        print(json.dumps({'publish_status': 'RemoteConflict'}))
        return
    lease = '--force-with-lease=' + branch + ':' + (observed or '')
    # The lease is only a race guard: fast-forward was checked above.
    git(prefix + ['push', '--porcelain', lease, '--', remote, c['head_sha'] + ':' + branch], environment, limit, True)
    after = probe()
    status = 'Published' if after == c['head_sha'] else ('RemoteConflict' if after != observed else 'NeedsAttention')
    print(json.dumps({'publish_status': status}))


try:
    main()
except Exception:
    # The controller reports a stable failure, never subprocess/token details.
    try:
        permissions()
    except Exception:
        pass
    print('repository.transfer_failed', file=sys.stderr)
    sys.exit(70)
