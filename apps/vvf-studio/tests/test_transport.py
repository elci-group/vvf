import hashlib
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import io
from pathlib import Path
import shutil
import ssl
import subprocess
import sys
import tempfile
import threading
import unittest
from unittest.mock import patch

sys.path.insert(0,str(Path(__file__).resolve().parents[1]))
import transport


class Policy(unittest.TestCase):
    def test_url_validation(self):
        for url in ["http://example.com/a","file:///etc/passwd","https://name:pass@example.com/",
                    "https://example.com/a?secret=1","https://example.com/a#x","https://example.com/\n",
                    "https://","https://x:99999/"]:
            with self.subTest(url=url), self.assertRaises(transport.TransportError):
                transport.validate_url(url)
        self.assertEqual(transport.validate_url("https://example.com/a"),("example.com",443,"/a"))

    def test_private_ip_policy(self):
        with patch("socket.getaddrinfo",return_value=[(2,1,6,"",("127.0.0.1",443))]):
            with self.assertRaises(transport.TransportError):
                transport.verified_address("localhost",443)
            self.assertEqual(transport.verified_address("localhost",443,"127.0.0.1"),"127.0.0.1")

    def test_mixed_rebinding_addresses(self):
        with patch("socket.getaddrinfo",return_value=[(2,1,6,"",("8.8.8.8",443)),(2,1,6,"",("169.254.169.254",443))]):
            with self.assertRaises(transport.TransportError):
                transport.verified_address("example.com",443)


@unittest.skipUnless(shutil.which("openssl"),"openssl unavailable")
class TLSFixture(unittest.TestCase):
    def test_authorized_get_put_redirect_cap_and_hash(self):
        with tempfile.TemporaryDirectory() as tmp:
            root=Path(tmp)
            key,cert=root/"key.pem", root/"cert.pem"
            subprocess.run(["openssl","req","-x509","-newkey","rsa:2048","-nodes","-days","1","-keyout",str(key),
                "-out",str(cert),"-subj","/CN=127.0.0.1","-addext","subjectAltName=IP:127.0.0.1"],
                check=True,stdout=subprocess.DEVNULL,stderr=subprocess.DEVNULL)
            data=b"test media bytes"
            received=[]
            class Handler(BaseHTTPRequestHandler):
                def log_message(self,*args): pass
                def do_GET(self):
                    if self.path=="/redirect":
                        self.send_response(302)
                        self.send_header("Location","https://example.com/")
                        self.end_headers()
                        return
                    self.send_response(200)
                    self.send_header("Content-Length",str(len(data)))
                    self.end_headers()
                    self.wfile.write(data)
                def do_PUT(self):
                    received.append(self.rfile.read(int(self.headers["Content-Length"])))
                    self.send_response(201)
                    self.end_headers()
            server=ThreadingHTTPServer(("127.0.0.1",0),Handler)
            ctx=ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
            ctx.load_cert_chain(cert,key)
            server.socket=ctx.wrap_socket(server.socket,server_side=True)
            thread=threading.Thread(target=server.serve_forever,daemon=True)
            thread.start()
            url=f"https://127.0.0.1:{server.server_port}"
            kwargs={"explicit_local_ip":"127.0.0.1","cafile":str(cert)}
            try:
                out=io.BytesIO()
                self.assertEqual(transport.get(url+"/media",out,**kwargs),len(data))
                self.assertEqual(out.getvalue(),data)
                with self.assertRaises(transport.TransportError):
                    transport.get(url+"/redirect",io.BytesIO(),**kwargs)
                with self.assertRaises(transport.TransportError):
                    transport.get(url+"/media",io.BytesIO(),cap=1,**kwargs)
                path=root/"file"
                path.write_bytes(data)
                with self.assertRaises(transport.TransportError):
                    transport.put(url+"/upload",path,expected_sha256="0"*64,**kwargs)
                self.assertEqual(received,[])
                receipt=transport.put(url+"/upload",path,expected_sha256=hashlib.sha256(data).hexdigest(),**kwargs)
                self.assertEqual(received,[data])
                self.assertEqual(receipt["http_status"],201)
                self.assertEqual(receipt["remote_integrity"],"not independently confirmed")
            finally:
                server.shutdown()
                server.server_close()
                thread.join(timeout=5)


if __name__=="__main__":
    unittest.main()
