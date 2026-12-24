#!/usr/bin/env python3
"""Fetches and packs what the Karaoke add-on carries inside its file (run once before
`cargo build`; standard library only):

* data/model.bin     the weights of Spleeter's 2-stem model (Deezer, MIT licence), which take the
                     singer out of a song: 16-bit floats, from the ONNX conversion of the sherpa-onnx
                     project (k2-fsa), checked by SHA-256.
* data/ear.bin       the weights of YAMNet (Google, Apache License 2.0), which tell the singer from a
                     guitar: as the player's own repository has them (one byte each), and from
                     Google's file those of the three sounds the add-on asks for, both checked by
                     SHA-256.
* data/heights.bin   the weights of SwiftF0 (Lars Nieradzik, MIT licence), which hear how high the
                     singer sings, also where several voices sing together: from its package on
                     PyPI, checked by SHA-256.
* data/speech.bin    the weights of Whisper (OpenAI, MIT licence), its "base" size, which tell when
                     each word of the lyrics is sung: a byte or half of one each, and the pieces of text it
                     reads, from OpenAI's files on Hugging Face, checked by SHA-256.
* data/readings.bin  the readings of Japanese words for the small kana above the kanji: the
                     IPA dictionary (mecab-ipadic, NAIST licence), checked by SHA-256.

All are made the same way every time, so the add-on's file can be built again.
"""
import array
import hashlib
import io
import json
import os
import re
import struct
import sys
import tarfile
import time
import urllib.request
import zipfile
import zlib

HERE = os.path.dirname(os.path.abspath(__file__))
DATA = os.path.join(HERE, "data")
CACHE = os.path.join(DATA, "download")
MODEL_URL = ("https://github.com/k2-fsa/sherpa-onnx/releases/download/source-separation-models/"
             "sherpa-onnx-spleeter-2stems-fp16.tar.bz2")
MODEL_SHA = "d54561979bd2e08a51e7dbd99ac36bb47564e089eefd403636dbca93e811bba2"
DICT_COMMIT = "61b90ba6e669dc2d7d533d4a80d206f3b31d52b1"
DICT_URL = f"https://github.com/taku910/mecab/archive/{DICT_COMMIT}.tar.gz"
# (the archive's own bytes may change when GitHub packs it again: the files read are checked)
DICT_SHA = "e508a855ab63541c7093c0e0dbe5b08bb0a98ddafb8bcbfd103f3c129a80f74e"
EAR_COMMIT = "0a78391dd941cf49c88634e29e2b76a39bb91552"
EAR_URL = f"https://raw.githubusercontent.com/SU2H1/Universal-Music-Player/{EAR_COMMIT}/assets/moodnet/yamnet.bin"
EAR_SHA = "46eb36984766ea2ee89bc22f0823e18bfec8c7b3cb70b085eb98b9a11bdde571"
SOUNDS_URL = "https://storage.googleapis.com/audioset/yamnet.h5"
SOUNDS_SHA = "13c3308955bbfaef262f175ac9c40e47b134573a93984f009220dd7cc12a1744"
# where the last layer (1,024 numbers by 521 sounds, and a bias for each sound) is in that file,
# and the sounds: Singing, Musical instrument, Song
SOUNDS_AT, SOUNDS_BIAS_AT, SOUNDS_ALL = 13157944, 15294008, 521
SOUNDS = (24, 133, 261)

HEIGHTS_URL = "https://files.pythonhosted.org/packages/07/21/ac6c76119a776e4281da61e22828f992bb2e34b74edfcd3987dca97a6180/swift_f0-0.3.0-py3-none-any.whl"
HEIGHTS_SHA = "d7240c7c94b1d3e8f0e0cd2701b79be89a0f23a19cd5f944895a6518ecad72f3"
# the weights and the bias of each convolution in that file, in the order src/heights.rs reads
# them in, and the bands of its three spectra (where each weight is, the weights)
HEIGHTS_LAYERS = ((353, 354), (357, 358), (361, 362), (366, 367), (370, 371), (375, 376), (379, 380), (384, 385), (388, 389),
                  (393, 394), (397, 398), (402, 403), (406, 407), (413, 414), (417, 418), (425, 426), (430, 431), (434, 435))
HEIGHTS_BANDS = ((123, 124), (241, 242), (342, 343))

SPEECH_URL = "https://huggingface.co/openai/whisper-base/resolve/e37978b90ca9030d5170a5c07aadb050351a65bb/"
SPEECH_SHA = "07cadb9f25677c8d50df603e66a98fbd842cce45047139baeb16e6219a1e807b"
SPEECH_WORDS_SHA = "8f680bba319e01a653d2e8a5dbc17a9157179e0576e6ce74ce0c06356c6e24f9"
# its layers for the sound and those for the words that are needed, numbers and pieces of text
SPEECH_HEARS, SPEECH_READS, SPEECH_DEEP, SPEECH_TEXT = 6, 5, 512, 50257


def fetch(url, name):
    path = os.path.join(CACHE, name)
    if os.path.exists(path):
        return open(path, "rb").read()
    os.makedirs(CACHE, exist_ok=True)
    for i in range(4):
        try:
            with urllib.request.urlopen(url, timeout=120) as r:
                data = r.read()
            break
        except OSError as e:
            if i == 3:
                raise
            print(f"{url}: {e}, trying again", file=sys.stderr)
            time.sleep(5 * (i + 1))
    with open(path + ".tmp", "wb") as f:
        f.write(data)
    os.replace(path + ".tmp", path)
    return data


def check(data, sha, what):
    got = hashlib.sha256(data).hexdigest()
    if got != sha:
        sys.exit(f"ERROR: {what} has the SHA-256 {got}, not {sha}")


# ------------------------------------------------------------------- the ONNX file ---
def fields(buf):
    """The fields of a protobuf message: (number, value)."""
    i = 0

    def varint(i):
        n = shift = 0
        while True:
            b = buf[i]
            i += 1
            n |= (b & 127) << shift
            if b < 128:
                return n, i
            shift += 7

    while i < len(buf):
        key, i = varint(i)
        kind = key & 7
        if kind == 0:
            v, i = varint(i)
        elif kind == 2:
            n, i = varint(i)
            v = buf[i:i + n]
            i += n
        elif kind == 5:
            v = buf[i:i + 4]
            i += 4
        elif kind == 1:
            v = buf[i:i + 8]
            i += 8
        else:
            sys.exit("ERROR: the model is not a protobuf file")
        yield key >> 3, v


def tensors(onnx):
    """The weights of an ONNX file by name, with the names Identity nodes give them."""
    graph = next(v for n, v in fields(onnx) if n == 7)
    out, same = {}, {}
    for n, v in fields(graph):
        if n == 5:  # initializer
            name, raw, dims = "", b"", []
            for k, x in fields(v):
                if k == 1:
                    dims += [x] if isinstance(x, int) else list(x)
                elif k == 8:
                    name = bytes(x).decode()
                elif k == 9:
                    raw = bytes(x)
            out[name] = raw
        elif n == 1:  # node
            ins, outs, op = [], [], ""
            for k, x in fields(v):
                if k == 1:
                    ins.append(bytes(x).decode())
                elif k == 2:
                    outs.append(bytes(x).decode())
                elif k == 4:
                    op = bytes(x).decode()
            if op == "Identity":
                same[outs[0]] = ins[0]
    for name, source in same.items():
        out[name] = out[source]
    return out


def model():
    data = fetch(MODEL_URL, "model.tar.bz2")
    check(data, MODEL_SHA, "the separation model")
    tar = tarfile.open(fileobj=io.BytesIO(data), mode="r:bz2")
    # the order src/net.rs reads them in: (name, numbers)
    order = []
    ch = [2, 16, 32, 64, 128, 256, 512]
    for i in range(6):
        n = "" if i == 0 else str(i)
        order += [(f"conv{n}.weight", ch[i] * ch[i + 1] * 25), (f"conv{n}.bias", ch[i + 1])]
        if i < 5:
            order += [(f"bn{n}.{k}", ch[i + 1]) for k in ("weight", "bias", "running_mean", "running_var")]
    up_in, up_out = [512, 512, 256, 128, 64, 32], [256, 128, 64, 32, 16, 1]
    for i in range(6):
        order += [(f"up{i + 1}.weight", up_in[i] * up_out[i] * 25), (f"up{i + 1}.bias", up_out[i])]
        order += [(f"bn{i + 5}.{k}", up_out[i]) for k in ("weight", "bias", "running_mean", "running_var")]
    order += [("up7.weight", 32), ("up7.bias", 2)]
    out = [b"UMPKNET1"]
    for part in ("vocals", "accompaniment"):
        member = next(m for m in tar.getmembers() if m.name.endswith(f"/{part}.fp16.onnx"))
        t = tensors(memoryview(tar.extractfile(member).read()))
        for name, numbers in order:
            if len(t[name]) != numbers * 2:
                sys.exit(f"ERROR: {part} {name} holds {len(t[name]) // 2} numbers, not {numbers}")
            out.append(t[name])
    return b"".join(out)


def ear():
    weights = fetch(EAR_URL, "yamnet.bin")
    check(weights, EAR_SHA, "the listening network")
    whole = fetch(SOUNDS_URL, "yamnet.h5")
    check(whole, SOUNDS_SHA, "the listening network's sounds")
    out = [weights]
    for sound in SOUNDS:
        out.append(whole[SOUNDS_BIAS_AT + 4 * sound:][:4])
        out += [whole[SOUNDS_AT + 4 * (i * SOUNDS_ALL + sound):][:4] for i in range(1024)]
    return b"".join(out)


def heights():
    data = fetch(HEIGHTS_URL, "swift_f0.whl")
    check(data, HEIGHTS_SHA, "the pitch network")
    t = tensors(memoryview(zipfile.ZipFile(io.BytesIO(data)).read("swift_f0/model.onnx")))
    out = [b"UMPKHGT1"]
    for places, weights in HEIGHTS_BANDS:
        bands = [[] for _ in range(128)]
        for at, weight in zip(struct.iter_unpack("<i", t[f"v{places}"]), struct.iter_unpack("4s", t[f"v{weights}"])):
            bands[at[0] % 128].append((at[0] // 128, weight[0]))
        for band in bands:
            band.sort()
            if [b[0] for b in band] != list(range(band[0][0], band[0][0] + len(band))):
                sys.exit("ERROR: a band of the pitch network has gaps")
            out.append(struct.pack("<HH", band[0][0], len(band)) + b"".join(b[1] for b in band))
    for weights, bias in HEIGHTS_LAYERS:
        out += [t[f"v{weights}"], t[f"v{bias}"]]
    return b"".join(out)


def bytes_of(numbers, columns):
    """Weights in one byte each: the scale of each row of `columns`, then the rows."""
    scales, rows = array.array("f"), []
    for i in range(0, len(numbers), columns):
        row = numbers[i:i + columns]
        most = max(max(row), -min(row)) or 1.0
        by = 127 / most
        scales.append(most / 127)
        rows.append(bytes([int(v * by + 128.5) for v in row]))
    return scales.tobytes() + b"".join(rows)


def halves_of(numbers, columns):
    """... in half a byte each, two in a byte: a scale for each `columns` of them, then all."""
    scales, rows = array.array("f"), []
    for i in range(0, len(numbers), columns):
        row = numbers[i:i + columns]
        most = max(max(row), -min(row)) or 1.0
        by = 7 / most
        scales.append(most / 7)
        q = [int(v * by + 8.5) for v in row]
        rows.append(bytes([a | b << 4 for a, b in zip(q[::2], q[1::2])]))
    return scales.tobytes() + b"".join(rows)


def speech():
    data = fetch(SPEECH_URL + "model.safetensors", "whisper.safetensors")
    check(data, SPEECH_SHA, "the speech network")
    words = fetch(SPEECH_URL + "vocab.json", "whisper.json")
    check(words, SPEECH_WORDS_SHA, "the speech network's words")
    size, = struct.unpack("<Q", data[:8])
    places = json.loads(data[8:8 + size])

    def numbers(name):
        a, b = places[f"model.{name}"]["data_offsets"]
        return array.array("f", data[8 + size + a:8 + size + b])

    def norm(name):
        return numbers(name + ".weight").tobytes() + numbers(name + ".bias").tobytes()

    def dense(name, columns, bias=True):
        return bytes_of(numbers(name + ".weight"), columns) + (numbers(name + ".bias").tobytes() if bias else b"")

    def attention(name, whole=True):
        out = dense(name + ".q_proj", SPEECH_DEEP) + dense(name + ".k_proj", SPEECH_DEEP, False)
        return out + (dense(name + ".v_proj", SPEECH_DEEP) + dense(name + ".out_proj", SPEECH_DEEP) if whole else b"")

    def rest(name):
        return norm(name + ".final_layer_norm") + dense(name + ".fc1", SPEECH_DEEP) + dense(name + ".fc2", 4 * SPEECH_DEEP)

    # the order src/speech.rs reads them in
    out = [b"UMPKSPE1", dense("encoder.conv1", 3 * 80), dense("encoder.conv2", 3 * SPEECH_DEEP)]
    for i in range(SPEECH_HEARS):
        name = f"encoder.layers.{i}"
        out += [norm(name + ".self_attn_layer_norm"), attention(name + ".self_attn"), rest(name)]
    out.append(norm("encoder.layer_norm"))
    out += [halves_of(numbers("decoder.embed_tokens.weight"), 32), bytes_of(numbers("decoder.embed_positions.weight"), SPEECH_DEEP)]
    for i in range(SPEECH_READS):
        name, whole = f"decoder.layers.{i}", i + 1 < SPEECH_READS
        out += [norm(name + ".self_attn_layer_norm"), attention(name + ".self_attn"),
                norm(name + ".encoder_attn_layer_norm"), attention(name + ".encoder_attn", whole)]
        if whole:
            # (of the last layer only where it looks counts)
            out.append(rest(name))
    # the words: that file writes each byte as a letter of its own
    plain = [*range(33, 127), *range(161, 173), *range(174, 256)]
    letters = {chr(b): b for b in plain}
    letters.update({chr(256 + i): b for i, b in enumerate(b for b in range(256) if b not in plain)})
    pieces = [b""] * SPEECH_TEXT
    for word, i in json.loads(words).items():
        if i < SPEECH_TEXT:
            pieces[i] = bytes(letters[c] for c in word)
    return b"".join(out) + bytes(len(p) for p in pieces) + b"".join(pieces)


# ----------------------------------------------------------------- the dictionary ---
def hiragana(s):
    return "".join(chr(ord(c) - 0x60) if "ァ" <= c <= "ヶ" else c for c in s)


def readings():
    data = fetch(DICT_URL, "mecab.tar.gz")
    tar = tarfile.open(fileobj=io.BytesIO(data), mode="r:gz")
    files = {}
    for m in tar.getmembers():
        if "/mecab-ipadic/" in m.name and re.search(r"\.csv$|matrix\.def$|unk\.def$|char\.def$", m.name):
            files[m.name.rsplit("/", 1)[1]] = tar.extractfile(m).read()
    h = hashlib.sha256()
    for name in sorted(files):
        h.update(name.encode() + b"\0" + files[name])
    if h.hexdigest() != DICT_SHA:
        sys.exit(f"ERROR: the dictionary has the SHA-256 {h.hexdigest()}, not {DICT_SHA}")
    words = {}
    for name, raw in files.items():
        if not name.endswith(".csv"):
            continue
        for line in raw.decode("euc_jp").splitlines():
            p = line.split(",")
            surface, left, right, cost = p[0], int(p[1]), int(p[2]), int(p[3])
            reading = hiragana(p[11]) if len(p) > 11 else ""
            key = (surface, left, right)
            if key not in words or cost < words[key][0]:
                words[key] = (cost, "" if reading in ("*", hiragana(surface)) else reading)
    unk = {}
    for line in files["unk.def"].decode("euc_jp").splitlines():
        p = line.split(",")
        k = (p[0], int(p[1]), int(p[2]))
        unk[k] = min(int(p[3]), unk.get(k, 1 << 30))
    lines = files["matrix.def"].decode("ascii").split("\n")
    n_right, n_left = map(int, lines[0].split())
    matrix = [0] * (n_right * n_left)
    for line in lines[1:]:
        if line.strip():
            r, l, c = map(int, line.split())
            matrix[r * n_left + l] = c
    kinds = ["DEFAULT", "KANJI", "HIRAGANA", "KATAKANA", "ALPHA", "NUMERIC", "SYMBOL"]
    out = io.BytesIO()
    out.write(struct.pack("<HH", n_right, n_left))
    out.write(struct.pack(f"<{len(matrix)}h", *matrix))
    rows = [(kinds.index(k), l, r, c) for (k, l, r), c in sorted(unk.items()) if k in kinds]
    out.write(struct.pack("<I", len(rows)))
    for r in rows:
        out.write(struct.pack("<HHHh", *r))
    # words by their UTF-8 bytes: the numbers first, then the texts, each with its length
    items = sorted((s.encode(), l, r, c, y.encode()) for (s, l, r), (c, y) in words.items())
    items = [i for i in items if len(i[0]) < 256 and len(i[4]) < 256]
    out.write(struct.pack("<I", len(items)))
    for col, fmt in ((1, "H"), (2, "H"), (3, "h")):
        out.write(struct.pack(f"<{len(items)}{fmt}", *(i[col] for i in items)))
    out.write(bytes(len(i[0]) for i in items))
    out.write(bytes(len(i[4]) for i in items))
    out.write(b"".join(i[0] for i in items))
    out.write(b"".join(i[4] for i in items))
    print(f"{len(items)} words")
    c = zlib.compressobj(9, zlib.DEFLATED, -15)
    return b"UMPKDIC1" + struct.pack("<I", out.tell()) + c.compress(out.getvalue()) + c.flush()


def main():
    os.makedirs(DATA, exist_ok=True)
    for name, make in (("model.bin", model), ("ear.bin", ear), ("heights.bin", heights), ("speech.bin", speech), ("readings.bin", readings)):
        path = os.path.join(DATA, name)
        if os.path.exists(path):
            print(f"{name} is there already")
            continue
        data = make()
        with open(path + ".tmp", "wb") as f:
            f.write(data)
        os.replace(path + ".tmp", path)
        print(f"{name}: {len(data)} bytes, sha256 {hashlib.sha256(data).hexdigest()}")


if __name__ == "__main__":
    main()
