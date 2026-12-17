"""Adapter between local PDF operations and an installed pyHanko library."""

import json
import logging
import sys

from pyhanko.pdf_utils.incremental_writer import IncrementalPdfFileWriter
from pyhanko.pdf_utils.reader import PdfFileReader
from pyhanko.sign import signers
from pyhanko.sign.fields import SigFieldSpec, SigSeedSubFilter
from pyhanko.sign.validation import validate_pdf_signature
from pyhanko_certvalidator import ValidationContext


def sign():
    identity = signers.SimpleSigner.load_pkcs12(
        "identity.p12", passphrase=sys.stdin.buffer.read(127)
    )
    if identity is None:
        raise ValueError("invalid local signing identity")
    name = "LirisSignature"
    metadata = signers.PdfSignatureMetadata(
        field_name=name, md_algorithm="sha256", subfilter=SigSeedSubFilter.PADES
    )
    signer = signers.PdfSigner(metadata, identity, new_field_spec=SigFieldSpec(name))
    with open("input.pdf", "rb") as source, open("signed.pdf", "xb") as output:
        signer.sign_pdf(IncrementalPdfFileWriter(source), output=output)


def label(text):
    return "".join(char if char.isprintable() else " " for char in text)[:256]


def verify():
    with open("input.pdf", "rb") as source:
        signatures = PdfFileReader(source).embedded_signatures
        if len(signatures) > 32:
            raise ValueError("too many PDF signatures")
        report = []
        for entry in signatures:
            context = ValidationContext(trust_roots=[], allow_fetching=False)
            checked = validate_pdf_signature(
                entry, signer_validation_context=context, skip_diff=True
            )
            report.append({
                "field": label(entry.field_name),
                "signature_valid": checked.valid,
                "byte_range_intact": checked.intact,
                "coverage": checked.coverage.name.lower(),
                "certificate_sha256": checked.signing_cert.sha256.hex(),
                "signer_subject": label(checked.signing_cert.subject.human_friendly),
            })
        print(json.dumps(report))


logging.disable(logging.CRITICAL)
try:
    mode = sys.argv[1]
    if mode == "sign":
        sign()
    elif mode == "verify":
        verify()
    elif mode != "probe":
        sys.exit(1)
except Exception:
    sys.exit(1)
