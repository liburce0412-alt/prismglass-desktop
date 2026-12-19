"""Serve generated release fixtures only over ephemeral localhost TLS."""
from functools import partial
from http.server import SimpleHTTPRequestHandler, ThreadingHTTPServer
import json
from pathlib import Path
import socket
import ssl
import sys
from urllib.parse import urlsplit

root, certificate, key, port_file = sys.argv[1:]


class ReleaseHandler(SimpleHTTPRequestHandler):
    def copyfile(self, source, output):
        fixture = Path(root)
        try:
            interrupted_path = (fixture / '.interrupt').read_text(encoding='ascii')
        except FileNotFoundError:
            interrupted_path = None
        path = urlsplit(self.path).path
        if path != interrupted_path:
            return super().copyfile(source, output)

        # send_head already declared the full asset length. Break this connection
        # after writing a real fragment so the client must discard the partial asset.
        prefix = source.read(32 * 1024)
        output.write(prefix)
        output.flush()
        receipt = fixture.parent / 'interrupted-download.json'
        receipt.write_text(json.dumps({'path': path, 'bytesSent': len(prefix)}), encoding='ascii')
        self.close_connection = True
        self.connection.shutdown(socket.SHUT_RDWR)


server = ThreadingHTTPServer(('127.0.0.1', 0), partial(ReleaseHandler, directory=root))
context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
context.load_cert_chain(certificate, key)
server.socket = context.wrap_socket(server.socket, server_side=True)
Path(port_file).write_text(str(server.server_port), encoding='ascii')
server.serve_forever()
