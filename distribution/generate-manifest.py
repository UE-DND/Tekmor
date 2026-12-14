#!/usr/bin/env python3
import argparse
import base64
import hashlib
import json
import os
import subprocess
import tempfile
from pathlib import Path


def sha256_and_size(path: Path) -> tuple[str, int]:
    h = hashlib.sha256()
    size = 0
    with path.open("rb") as f:
        while chunk := f.read(65536):
            h.update(chunk)
            size += len(chunk)
    return h.hexdigest(), size


def sign_ed25519(data: bytes, private_key_b64: str) -> str:
    raw = base64.b64decode(private_key_b64.strip())
    if len(raw) not in (32, 64):
        raise ValueError(f"Expected 32-byte seed or 64-byte key, got {len(raw)} bytes")
    seed = raw[:32]

    try:
        from cryptography.hazmat.primitives.asymmetric.ed25519 import Ed25519PrivateKey

        key = Ed25519PrivateKey.from_private_bytes(seed)
        return base64.b64encode(key.sign(data)).decode("ascii")
    except ImportError:
        pkcs8_prefix = bytes.fromhex("302e020100300506032b657004220420")
        with tempfile.TemporaryDirectory() as tmp:
            key_path = Path(tmp) / "ed25519.der"
            msg_path = Path(tmp) / "manifest.bin"
            sig_path = Path(tmp) / "manifest.sig"
            key_path.write_bytes(pkcs8_prefix + seed)
            msg_path.write_bytes(data)
            subprocess.run(
                [
                    "openssl",
                    "pkeyutl",
                    "-sign",
                    "-inkey",
                    str(key_path),
                    "-keyform",
                    "DER",
                    "-rawin",
                    "-in",
                    str(msg_path),
                    "-out",
                    str(sig_path),
                ],
                check=True,
            )
            return base64.b64encode(sig_path.read_bytes()).decode("ascii")


def main() -> None:
    parser = argparse.ArgumentParser(description="Generate and sign Tekmor release-manifest.json")
    parser.add_argument("--version", required=True)
    parser.add_argument("--release-url", required=True)
    parser.add_argument("--base-download-url", required=True)
    parser.add_argument("--macos-dmg", type=Path)
    parser.add_argument("--windows-x64-msix", type=Path)
    parser.add_argument("--windows-arm64-msix", type=Path)
    parser.add_argument("--out-dir", type=Path, required=True)
    parser.add_argument("--private-key-b64", default=os.environ.get("TEKMOR_UPDATE_PRIVATE_KEY", ""))
    args = parser.parse_args()

    artifacts = {}
    entries = [
        ("darwin-arm64", args.macos_dmg, "dmg", "15.0"),
        ("windows-x64", args.windows_x64_msix, "msix", "10.0.18362.0"),
        ("windows-arm64", args.windows_arm64_msix, "msix", "10.0.18362.0"),
    ]
    base_url = args.base_download_url.rstrip("/")

    for key, file_path, fmt, min_os in entries:
        if file_path and file_path.is_file():
            digest, size = sha256_and_size(file_path)
            artifacts[key] = {
                "url": f"{base_url}/{file_path.name}",
                "sha256": digest,
                "size": size,
                "format": fmt,
                "min_os": min_os,
            }

    manifest = {
        "version": 1,
        "app_version": args.version,
        "release_url": args.release_url,
        "notes_only": len(artifacts) == 0,
        "artifacts": artifacts,
    }

    args.out_dir.mkdir(parents=True, exist_ok=True)
    manifest_bytes = json.dumps(manifest, indent=2, sort_keys=True).encode("utf-8")
    manifest_path = args.out_dir / "release-manifest.json"
    manifest_path.write_bytes(manifest_bytes)
    print(f"Wrote {manifest_path}")

    if args.private_key_b64.strip():
        sig_b64 = sign_ed25519(manifest_bytes, args.private_key_b64)
        sig_path = args.out_dir / "release-manifest.json.sig"
        sig_path.write_text(sig_b64 + "\n", encoding="utf-8")
        print(f"Wrote {sig_path}")


if __name__ == "__main__":
    main()
