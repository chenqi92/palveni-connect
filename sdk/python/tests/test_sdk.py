from __future__ import annotations

import os
import pathlib
import sys
import unittest

import palveni_connect as pc


class PalveniConnectPythonSdkTest(unittest.TestCase):
    def test_device_keys_and_lock_certificates(self) -> None:
        secret = pc.generate_device_secret()
        self.assertEqual(len(secret), 32)
        pub = pc.device_public_key(secret)
        self.assertEqual(len(pub), 64)

        with self.assertRaises(pc.ConnectError):
            pc.device_public_key(b"short")

        lock = pc.generate_lock_key()
        restored = pc.lock_key_from_secret(lock.secret)
        self.assertEqual(lock.public_key, restored.public_key)
        self.assertEqual(lock.fingerprint, pc.lock_key_fingerprint(lock.public_key))

        cert = pc.sign_device_certificate(lock.secret, pub, "pytest-device", [], [], None)
        self.assertTrue(len(cert) > 32)

    def test_file_keychain_and_client_restore(self) -> None:
        import tempfile

        with tempfile.TemporaryDirectory() as td:
            kc_path = pathlib.Path(td) / "sub" / "client.json"
            kc = pc.FileKeychain(kc_path)

            s1 = kc.device_secret()
            s2 = kc.device_secret()
            self.assertEqual(s1, s2)
            if sys.platform != "win32":
                mode = os.stat(kc_path).st_mode & 0o777
                self.assertEqual(mode, 0o600)

            kc.set_session_token("sess_test_123")
            kc.set_device_id("dev_test_001")
            lock = kc.lock_key_creating_if_needed()
            self.assertEqual(lock.public_key, kc.lock_key_creating_if_needed().public_key)

            client = pc.restore_client(
                "https://connect.palveni.com",
                kc,
                alternate_urls=["https://backup.connect.palveni.com"],
            )
            self.assertEqual(client.session_token(), "sess_test_123")
            self.assertEqual(client.device_public_key(), pc.device_public_key(s1))

            cert = pc.certify_this_device(client, lock, "mac-python", keychain=kc)
            self.assertIn(cert, kc.certificates())
            client.set_dns_servers(["223.5.5.5", "1.1.1.1"])


if __name__ == "__main__":
    unittest.main()
