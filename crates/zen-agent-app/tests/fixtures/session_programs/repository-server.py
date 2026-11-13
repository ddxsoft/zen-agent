#!/usr/local/bin/python3
"""Local HTTPS Git fixture only. Never uses the developer's repository remotes."""
import base64
import http.server
import os
import ssl
import subprocess


class Handler(http.server.BaseHTTPRequestHandler):
    def log_message(self, *_):
        pass

    def do_GET(self):
        self.respond()

    def do_POST(self):
        self.respond()

    def respond(self):
        if self.headers.get('Authorization') != 'Basic ' + base64.b64encode(b'oauth2:m2-fixture-secret').decode():
            self.send_response(401)
            self.send_header('WWW-Authenticate', 'Basic realm="M2 fixture"')
            self.end_headers()
            return
        path, _, query = self.path.partition('?')
        if path.startswith('/redirect.git'):
            self.send_response(302)
            self.send_header('Location', 'https://127.0.0.2:19443/repo.git')
            self.end_headers()
            return
        length = int(self.headers.get('Content-Length', '0'))
        if length > 1048576:
            self.send_error(413)
            return
        environment = {'PATH': '/usr/bin:/bin', 'GIT_CONFIG_NOSYSTEM': '1', 'GIT_CONFIG_GLOBAL': '/dev/null',
                       'GIT_PROJECT_ROOT': '/srv', 'GIT_HTTP_EXPORT_ALL': '1', 'REQUEST_METHOD': self.command,
                       'PATH_INFO': path, 'QUERY_STRING': query, 'CONTENT_TYPE': self.headers.get('Content-Type', ''),
                       'CONTENT_LENGTH': str(length), 'REMOTE_USER': 'fixture', 'SERVER_PROTOCOL': 'HTTP/1.1'}
        output = subprocess.run(['/usr/lib/git-core/git-http-backend'], input=self.rfile.read(length),
                                env=environment, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, check=True).stdout
        header, body = output.split(b'\r\n\r\n', 1)
        headers = [line.decode().split(':', 1) for line in header.split(b'\r\n')]
        status = next((int(value.strip().split(' ')[0]) for key, value in headers if key.lower() == 'status'), 200)
        self.send_response(status)
        for key, value in headers:
            if key.lower() != 'status':
                self.send_header(key, value.strip())
        self.send_header('Content-Length', str(len(body)))
        self.end_headers()
        self.wfile.write(body)


server = http.server.ThreadingHTTPServer(('0.0.0.0', 8443), Handler)
context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
context.load_cert_chain('/certs/cert.pem', '/certs/key.pem')
server.socket = context.wrap_socket(server.socket, server_side=True)
server.serve_forever()
