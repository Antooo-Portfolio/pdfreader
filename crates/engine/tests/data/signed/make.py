"""Fabrique les PDF signés par d'autres outils (OpenSSL) que PDFReader doit savoir contrôler.

À relancer seulement pour changer ces fichiers :  python make.py
Autorités et signataires sont fictifs ; leurs clés, temporaires, sont effacées à la fin.
"""
import hashlib, pathlib, subprocess, tempfile

HERE = pathlib.Path(__file__).parent
FROM, UNTIL = "20260101000000Z", "20560101000000Z"
CNF = """
[req]
distinguished_name = dn
prompt = no
[dn]
[ca]
basicConstraints = critical,CA:TRUE
keyUsage = critical,keyCertSign,cRLSign
[person]
basicConstraints = critical,CA:FALSE
keyUsage = critical,digitalSignature,nonRepudiation
[tsa]
basicConstraints = critical,CA:FALSE
keyUsage = critical,digitalSignature
extendedKeyUsage = critical,timeStamping
[stamp]
default_policy = 1.2.3.4.1
digests = sha256
signer_digest = sha256
serial = SERIAL
ess_cert_id_alg = sha256
"""


def der(tag, body):
    n = len(body)
    head = bytes([n]) if n < 128 else bytes([0x80 | (n.bit_length() + 7) // 8]) + n.to_bytes((n.bit_length() + 7) // 8, "big")
    return bytes([tag]) + head + body


def items(b):
    out, i = [], 0
    while i < len(b):
        n, j = b[i + 1], i + 2
        if n & 0x80:
            n, j = int.from_bytes(b[j : j + (n & 0x7F)], "big"), j + (n & 0x7F)
        out.append((b[i], b[j : j + n]))
        i = j + n
    return out


def pack(l):
    return b"".join(der(t, v) for t, v in l)


def signer_info(cms):
    """Chemin jusqu'au dernier signataire : ContentInfo > [0] > SignedData > SET > SignerInfo."""
    info = items(items(cms)[0][1])
    data = items(items(info[1][1])[0][1])
    return info, data, items(items(data[-1][1])[0][1])


def with_stamp(cms, stamp):
    """Ajoute un horodatage de la signature en attribut non signé."""
    info, data, si = signer_info(cms)
    token = stamp(si[-1][1])
    oid = bytes.fromhex("060b2a864886f70d010910020e")
    si.append((0xA1, der(0x30, oid + der(0x31, token))))
    data[-1] = (0x31, der(0x30, pack(si)))
    info[1] = (0xA0, der(0x30, pack(data)))
    return der(0x30, pack(info))


def pdf(sub, seal, name, date="D:20261223103000+01'00'"):
    """Une page, un champ de signature invisible ; `seal` calcule la signature des octets couverts."""
    room = 16384
    objs = [
        b"<</Type/Catalog/Pages 2 0 R/AcroForm<</Fields[5 0 R]/SigFlags 3>>>>",
        b"<</Type/Pages/Kids[3 0 R]/Count 1>>",
        b"<</Type/Page/Parent 2 0 R/MediaBox[0 0 300 200]/Contents 4 0 R/Annots[5 0 R]/Resources<</Font<</F<</Type/Font/Subtype/Type1/BaseFont/Helvetica>>>>>>>>",
        b"<</Length 44>>stream\nBT /F 18 Tf 40 100 Td (Contrat signe) Tj ET \nendstream",
        b"<</Type/Annot/Subtype/Widget/FT/Sig/T(Signature)/Rect[0 0 0 0]/F 132/P 3 0 R/V 6 0 R>>",
        f"<</Type/{'DocTimeStamp' if sub == 'ETSI.RFC3161' else 'Sig'}/Filter/Adobe.PPKLite/SubFilter/{sub}/M({date})/Name({name})/Reason(Accord)/ByteRange[0 AAAAAAAAAA BBBBBBBBBB CCCCCCCCCC]/Contents<".encode() + b"0" * (room * 2) + b">>>",
    ]
    out, at = bytearray(b"%PDF-1.7\n%\xe2\xe3\xcf\xd3\n"), []
    for i, o in enumerate(objs):
        at.append(len(out))
        out += b"%d 0 obj\n%s\nendobj\n" % (i + 1, o)
    x = len(out)
    out += b"xref\n0 7\n0000000000 65535 f \n" + b"".join(b"%010d 00000 n \n" % a for a in at) + b"trailer\n<</Size 7/Root 1 0 R>>\nstartxref\n%d\n%%%%EOF\n" % x
    a = out.index(b"/Contents<0") + 9
    b = out.index(b">", a) + 1
    for mark, n in ((b"AAAAAAAAAA", a), (b"BBBBBBBBBB", b), (b"CCCCCCCCCC", len(out) - b)):
        i = out.index(mark)
        out[i : i + 10] = b"%-10d" % n
    cms = seal(bytes(out[:a] + out[b:])).hex().encode()
    assert len(cms) <= room * 2, len(cms)
    out[a + 1 : a + 1 + len(cms)] = cms
    return bytes(out)


with tempfile.TemporaryDirectory() as tmp:
    tmp = pathlib.Path(tmp)

    def run(*args, data=None):
        p = subprocess.run(["openssl", *map(str, args)], cwd=tmp, input=data, capture_output=True)
        assert p.returncode == 0, p.stderr.decode(errors="replace")
        return p.stdout

    (tmp / "c.cnf").write_text(CNF)
    (tmp / "SERIAL").write_text("01")

    def person(key, subject, ext, issuer=None, algo=("RSA", "-pkeyopt", "rsa_keygen_bits:2048"), dates=(FROM, UNTIL)):
        run("genpkey", "-algorithm", *algo, "-out", key + ".key")
        sign = ["-CA", issuer + ".pem", "-CAkey", issuer + ".key"] if issuer else ["-key", key + ".key"]
        run("req", "-x509", "-new", "-config", "c.cnf", "-extensions", ext, "-subj", subject, "-utf8", *(["-key", key + ".key"] if issuer else []), *sign, "-not_before", dates[0], "-not_after", dates[1], "-out", key + ".pem")

    person("ca", "/CN=Autorite fictive PDFReader", "ca")
    person("rsa", "/CN=Camille Essai/O=Notaires fictifs", "person", "ca")
    person("ec", "/CN=Dominique Essai", "person", "ca", ("EC", "-pkeyopt", "ec_paramgen_curve:P-256"))
    person("old", "/CN=Certificat perime", "person", "ca", dates=("20200101000000Z", "20210101000000Z"))
    person("tsa", "/CN=Horodatage fictif", "tsa", "ca")

    def cms(who, *more, md="sha256", attached=False):
        return lambda data: run("cms", "-sign", "-binary", "-signer", who + ".pem", "-inkey", who + ".key", "-certfile", "ca.pem", "-md", md, "-outform", "DER", *(["-nodetach"] if attached else []), *more, data=data)

    def token(data):
        (tmp / "d").write_bytes(data)
        run("ts", "-query", "-data", "d", "-sha256", "-cert", "-out", "q")
        run("ts", "-reply", "-config", "c.cnf", "-section", "stamp", "-queryfile", "q", "-signer", "tsa.pem", "-inkey", "tsa.key", "-chain", "ca.pem", "-token_out", "-out", "t")
        return (tmp / "t").read_bytes()

    files = {
        "rsa-sha512": pdf("adbe.pkcs7.detached", cms("rsa", md="sha512"), "Camille Essai"),
        "ec-horodate": pdf("ETSI.CAdES.detached", lambda d: with_stamp(cms("ec", "-cades")(d), token), "Dominique Essai"),
        "rsa-pss": pdf("ETSI.CAdES.detached", cms("rsa", "-cades", "-keyopt", "rsa_padding_mode:pss"), "Camille Essai"),
        "ancien-sha1": pdf("adbe.pkcs7.sha1", lambda d: cms("rsa", md="sha1", attached=True)(hashlib.sha1(d).digest()), "Camille Essai"),
        "perime": pdf("adbe.pkcs7.detached", cms("old", "-noattr"), "Certificat perime", "D:20200615120000Z"),
        "horodatage": pdf("ETSI.RFC3161", token, ""),
        "tres-ancien": pdf("adbe.x509.rsa_sha1", lambda d: b"\x04\x02ab", "Camille Essai"),
    }
    for name, data in files.items():
        (HERE / f"{name}.pdf").write_bytes(data)
        print(name, len(data))
