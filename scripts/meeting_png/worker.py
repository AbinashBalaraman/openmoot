"""Private worker entry point; invoke only through the fixed sandbox launcher."""
import io
import json
from pathlib import Path
import sys
import warnings

import PIL
from PIL import Image, ImageFile, PngImagePlugin, UnidentifiedImageError, features

INPUT_CAP = 512 * 1024
OUTPUT_CAP = 512 * 1024
MAX_EDGE = 1920
MAX_PIXELS = 1920 * 1080
Image.MAX_IMAGE_PIXELS = MAX_PIXELS
ImageFile.LOAD_TRUNCATED_IMAGES = False
PngImagePlugin.MAX_TEXT_CHUNK = 64 * 1024
PngImagePlugin.MAX_TEXT_MEMORY = 256 * 1024
warnings.simplefilter("error", Image.DecompressionBombWarning)

class Rejected(ValueError):
    pass

class CappedOutput(io.BytesIO):
    def write(self, data):
        if self.tell() + len(data) > OUTPUT_CAP:
            raise Rejected("output_cap")
        return super().write(data)

def require_static(im):
    if im.format != "PNG" or im.get_format_mimetype() != "image/png" or getattr(im,"n_frames",1) != 1 or getattr(im,"is_animated",False):
        raise Rejected("not_static_png")
    if im.mode not in ("RGB", "RGBA", "P", "L", "LA", "1"):
        raise Rejected("unsupported_color_mode")
    width,height=im.size
    if not (0 < width <= MAX_EDGE and 0 < height <= MAX_EDGE and width * height <= MAX_PIXELS):
        raise Rejected("dimensions")

def normalize(data):
    if not data or len(data)>INPUT_CAP:
        raise Rejected("input_cap")
    with Image.open(io.BytesIO(data),formats=["PNG"]) as im:
        require_static(im)
        im.verify()
    with Image.open(io.BytesIO(data),formats=["PNG"]) as im:
        require_static(im)
        im.load()
        rgba=im.convert("RGBA")
        # Transfer pixels into a fresh object without copying input info,
        # palettes, text, EXIF, original file sections, or ICC profiles.
        canonical=Image.frombytes("RGBA",rgba.size,rgba.tobytes())
        out=CappedOutput()
        canonical.save(out,format="PNG",compress_level=6)
        return out.getvalue()

def dependency_check(package, pillow_version, zlib_version):
    if Path(PIL.__file__).resolve().parent != Path(package):
        raise Rejected("wrong_pillow_path")
    if PIL.__version__ != pillow_version or features.version_codec("zlib") != zlib_version:
        raise Rejected("wrong_decoder_version")

def preflight(pillow_version, zlib_version):
    if any(Path(p).exists() for p in ("/workspace", "/home", "/root", "/proc")):
        raise Rejected("unexpected_mounts")
    try:
        with open("/openmoot-png-worker.py", "ab"):
            pass
    except OSError:
        pass
    else:
        raise Rejected("writable_worker")
    source = io.BytesIO()
    pixel = (10, 20, 30, 255)
    Image.new("RGBA", (1, 1), pixel).save(source, format="PNG")
    with Image.open(io.BytesIO(normalize(source.getvalue())), formats=["PNG"]) as check:
        check.load()
        if check.size != (1, 1) or check.getpixel((0, 0)) != pixel:
            raise Rejected("preflight_roundtrip")
    return {"protocol":"openmoot-static-png/1","pillow":pillow_version,"zlib":zlib_version}

def main():
    try:
        if len(sys.argv) != 5 or sys.argv[1] not in ("preflight", "normalize"):
            raise Rejected("launcher_required")
        mode, package, pillow_version, zlib_version = sys.argv[1:]
        dependency_check(package, pillow_version, zlib_version)
        if mode == "preflight":
            print(json.dumps(preflight(pillow_version,zlib_version),separators=(",",":")))
            return 0
        answer=normalize(sys.stdin.buffer.read(INPUT_CAP+1))
    except Rejected as exc:
        print(str(exc),file=sys.stderr)
        return 2
    except (Image.DecompressionBombWarning,Image.DecompressionBombError):
        print("pixel_limit",file=sys.stderr)
        return 2
    except (UnidentifiedImageError,OSError,SyntaxError,ValueError,MemoryError):
        print("decode_rejected",file=sys.stderr)
        return 2
    sys.stdout.buffer.write(answer)
    return 0

if __name__=="__main__":
    raise SystemExit(main())
