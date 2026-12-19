"""Compare the Windows PDFium import signatures with the pinned SDK headers."""
from pathlib import Path
import re
import unittest

ROOT = Path(__file__).resolve().parent.parent
HEADERS = "\n".join(p.read_text(encoding="utf8") for p in (ROOT / "vendor/pdfium/include").glob("*.h"))
HEADERS = re.sub(r"//[^\n]*", "", HEADERS)
RUST = {
    "const FS_RECTF*": "*const RectF", "FPDF_WCHAR*": "*mut u16", "FPDF_ANNOT_APPEARANCEMODE": "i32",
    "void": "()", "FPDF_BOOL": "i32", "int": "i32", "FPDF_ANNOTATION_SUBTYPE": "i32",
    "unsigned long": "u32", "unsigned int": "u32", "FPDF_DWORD": "u32", "size_t": "usize",
    "unsigned char": "u8", "double": "f64", "float": "f32", "FS_FLOAT": "f32",
    "double*": "*mut f64", "int*": "*mut i32", "FPDF_BOOL*": "*mut i32", "FS_FLOAT*": "*mut f32",
    "unsigned short*": "*mut u16", "FPDF_BYTESTRING": "*const c_char", "FPDF_WIDESTRING": "*const u16",
    "void*": "*mut c_void", "const void*": "*const c_void", "FPDF_FILEWRITE*": "*mut c_void",
    "FPDF_FILEACCESS*": "*mut FileAccess", "FPDF_FORMFILLINFO*": "*mut FormInfo",
    "FS_SIZEF*": "*mut SizeF", "FS_RECTF*": "*mut RectF", "HDC": "*mut c_void",
    "FPDF_ANNOTATION*": "*mut FAnnot", "FPDF_LINK*": "*mut FLink",
    "FPDF_DOCUMENT": "FDoc", "FPDF_PAGE": "FPage", "FPDF_BITMAP": "FBitmap", "FPDF_FORMHANDLE": "FForm",
    "FPDF_TEXTPAGE": "FText", "FPDF_PAGELINK": "FWebLinks", "FPDF_BOOKMARK": "FBookmark",
    "FPDF_LINK": "FLink", "FPDF_ACTION": "FAction", "FPDF_DEST": "FDest", "FPDF_ANNOTATION": "FAnnot",
}
FN = r'unsafe extern "system" fn\([^)]*\)(?: -> [\w *]+)?'


class Signatures(unittest.TestCase):
    def check_imports(self, imports, count, types):
        self.assertGreater(count, 0)
        self.assertEqual(len(imports), count, "an import was not parsed")
        self.assertEqual(len({name for name, _ in imports}), count)
        for name, signature in imports:
            with self.subTest(name=name):
                c = re.search(r"FPDF_EXPORT\s+([^();]+?)\s+FPDF_CALLCONV\s+" + name + r"\s*\(([^)]*)\)\s*;", HEADERS)
                self.assertIsNotNone(c)
                args = [] if c[2].strip() in ("", "void") else c[2].split(",")
                params = [types[re.sub(r"\w+$", "", " ".join(arg.split())).strip()] for arg in args]
                result = types[" ".join(c[1].split())]
                expected = 'unsafe extern "system" fn(' + ", ".join(params) + ")"
                self.assertEqual(signature, expected if result == "()" else expected + " -> " + result)

    def test_viewer(self):
        code = (ROOT / "src/pdf/api.rs").read_text(encoding="utf8")
        table = code.split("pdfium_api! {")[1].split("}")[0]
        imports = [(name, sig) for sig, name in re.findall(r": (" + FN + r') = "(\w+)";', table)]
        imports += re.findall(r'resolve!\(module, "(\w+)", (' + FN + r")\)", code)
        self.check_imports(imports, table.count(";") + 1, RUST)

    def test_worker(self):
        code = (ROOT / "thumbnail/worker/src/pdf.rs").read_text(encoding="utf8")
        imports = re.findall(r'sym!\(\s*"(\w+)",\s*(' + FN + r")\s*\)", code)
        types = dict(RUST, FPDF_DOCUMENT="Handle", FPDF_PAGE="Handle", FPDF_BITMAP="Handle")
        types["void*"] = "Handle"
        self.check_imports(imports, code.count("sym!("), types)


if __name__ == "__main__":
    unittest.main()
