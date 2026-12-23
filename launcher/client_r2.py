"""Stage the stock client plus completed packs outside the repo. Publish the index last."""
import argparse
import hashlib
import json
import os
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path
from urllib.parse import quote
from urllib.request import urlopen
import xml.etree.ElementTree as ET
import zlib

BASE = "https://storage.googleapis.com/freerealmsexpanded-assets/"
SOURCE = "9555ac7c5361d1734334df99f03f0f2149b35ee579098ffb709c0ec91fd78b42"
ART = "5e57f099b10e10acafefc30e11447e5f9b7c697f26033a8ee7e30e2781f73c1d"
FILL = "0595d4f64f9e77bef5cdc1fee7cbb6aeb1c12e61837b82d0ef69b49c156bb4de"
# Reviewed completed packs and the stock manifest with fill rows applied.
EXTRA = {
    "Assets_010.pack": "2269d0df01473adb5a9fce7353c99fcbc89bd9a587b9782d295a7d3753c6f6f8",
    "Assets_011.pack": "1bf81eb9b087e33a30c0bf42145062b2686ceb7ebd9f4661a278be637b50a136",
    "Assets_012.pack": "61a8706ff8d6a3ae74a8d7acc95a138fc7368a8ca0347561090b3fcaf04e32c8",
    "Assets_013.pack": "6776881df4e63389967ff6508bf8baf891520cd0ecf4d7abeef6a64d6824e873",
    "Assets_014.pack": "b9f2ae28a2134dde188e6beec9261177c8950d01ee18b2119571e63cba607d9c",
    "Assets_015.pack": "c74e9c2db5a2c30ece92bf2624643d42f9e3782bc89b89660437bec630de6f9d",
    "Assets_016.pack": "a12b878d37cfa27da7ed8bbfbfa5dc0894e82e84d6a6befdc8b6e440d9de151e",
    "Assets_017.pack": "77861980f9ca4c3f3a0c121a7f7314d429f01ede2fd50884c61d8f25de5fd7e3",
    "Assets_manifest.txt": "de1f8849fb7e2617bf16645e98d65a0e7fbbe3be0fe87004f88500baa577a517"
}
BLOCK = 8 << 20
PREFIX = "client/v1/"


def digest(data):
    return hashlib.sha256(data).hexdigest()


def fetch(key):
    with urlopen(BASE + quote(key), timeout=90) as response:
        return response.read()


def inventory(root):
    import xxhash
    xml = fetch("client/v1/clientmanifest.xml")
    if digest(xml) != SOURCE:
        raise ValueError("Review the updated source inventory before packaging")

    def walk(node, prefix=""):
        for child in node:
            name = prefix + child.get("name", "")
            if child.tag == "Folder":
                yield from walk(child, name + "/" if name else "")
            elif name not in ("custom/icon_title_osfr_32.dds", "custom/whats_new_newitems_ad.dds"):
                yield name, child.attrib

    for name, attrs in sorted(walk(ET.fromstring(xml))):
        def stock(data):
            return len(data) == int(attrs["size"]) and xxhash.xxh64_intdigest(data) == int(attrs["hash"])
        path = root / name
        data = path.read_bytes() if path.is_file() else b""
        if not stock(data):
            print("Restoring stock bytes in staging:", name, flush=True)
            data = fetch("client/v1/client/" + name)
            if not stock(data):
                raise ValueError(name)
        yield name, data

    # Only the completed pack set, never settings, backups, logs or loose mods.
    for n in range(10, 19):
        name = f"Assets_{n:03}.pack"
        yield name, root / name
    yield "Assets_manifest.txt", root / "Assets_manifest.txt"
    yield "osfr-fill.txt", f"{FILL}\nAssets_018.pack\n".encode()
    art = "assets/assetpack000_000.pack"
    data = (root / art).read_bytes() if (root / art).is_file() else fetch("fill/v2/assetpack000_000.pack")
    if digest(data) != ART:
        raise ValueError(art)
    yield art, data


def stage(items, out):
    import io
    chunks, files = [], []
    (out / "chunks").mkdir(parents=True, exist_ok=True)

    def emit(raw):
        packed = zlib.compress(raw, 3)
        compressed = len(packed) < len(raw) * .98
        body = packed if compressed else raw
        key = digest(body)
        (out / "chunks" / key).write_bytes(body)
        chunks.append(dict(key=key, size=len(raw), zlib=compressed, sha256=digest(raw)))

    pending = bytearray()
    for name, source in items:
        if isinstance(source, Path) and (source.is_symlink() or source.is_junction()):
            raise ValueError(name)
        with (source.open("rb") if isinstance(source, Path) else io.BytesIO(source)) as stream:
            size = stream.seek(0, 2)
            stream.seek(0)
            if pending and len(pending) + size > BLOCK:
                emit(pending)
                pending.clear()
            h = hashlib.sha256()
            while block := stream.read(BLOCK):
                h.update(block)
                if size >= BLOCK:
                    emit(block)
                else:
                    pending.extend(block)
            if stream.tell() != size:
                raise ValueError(f"File changed: {name}")
            if name in EXTRA and h.hexdigest() != EXTRA[name]:
                raise ValueError(f"Unreviewed asset file: {name}")
            if name == "Assets_018.pack" and h.hexdigest() != FILL:
                raise ValueError("Unexpected fill pack")
            files.append(dict(path=name, size=size, sha256=h.hexdigest()))
    if pending:
        emit(pending)
    index = json.dumps(dict(version=1, files=files, chunks=chunks), separators=(",", ":")).encode()
    pin = digest(index)
    (out / f"{pin}.json").write_bytes(index)
    print(pin, len(files), "files", len(chunks), "chunks", sum(f["size"] for f in files), "bytes")
    return pin


def publish(out, pin, endpoint, bucket):
    import boto3
    from botocore.config import Config
    index = (out / f"{pin}.json").read_bytes()
    if digest(index) != pin:
        raise ValueError("Wrong index pin")
    s3 = boto3.client("s3", endpoint_url=endpoint, region_name="auto",
                      config=Config(signature_version="s3v4", request_checksum_calculation="when_required"))
    existing = {o["Key"]: o["ETag"] for page in s3.get_paginator("list_objects_v2").paginate(
        Bucket=bucket, Prefix=PREFIX) for o in page.get("Contents", [])}

    def upload(key):
        data = index if key.endswith(".json") else (out / key).read_bytes()
        if digest(data) != Path(key).stem:
            raise ValueError(key)
        etag = '"' + hashlib.md5(data, usedforsecurity=False).hexdigest() + '"'
        if existing.get(PREFIX + key) != etag:
            result = s3.put_object(Bucket=bucket, Key=PREFIX + key, Body=data,
                                   CacheControl="public,max-age=31536000,immutable",
                                   ContentType="application/json" if key.endswith(".json") else "application/octet-stream")
            if result["ETag"] != etag:
                raise ValueError(f"Upload mismatch: {key}")

    with ThreadPoolExecutor(6) as pool:
        list(pool.map(upload, sorted({"chunks/" + c["key"] for c in json.loads(index)["chunks"]})))
    upload(pin + ".json")
    print("Published", PREFIX + pin + ".json")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("out", type=Path)
    parser.add_argument("--client", type=Path, default=Path(os.getenv("LOCALAPPDATA", ".")) / "FreeRealmsExpanded/client")
    parser.add_argument("--publish", metavar="PIN")
    parser.add_argument("--endpoint")
    parser.add_argument("--bucket", default="freerealms")
    args = parser.parse_args()
    if args.publish:
        if not args.endpoint:
            parser.error("--endpoint required for publishing")
        publish(args.out, args.publish, args.endpoint, args.bucket)
    else:
        stage(inventory(args.client), args.out)
