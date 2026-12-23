"""Trust-pinned Linux supervisor; codecs run only in the isolated child.
Exit 0: protocol receipt or checked WebM. Exit 3: unsupported input.
Exit 2: unavailable worker/runtime. No raw parser diagnostics leave this file.
"""
import hashlib
import json
import os
from contextlib import ExitStack
from fractions import Fraction
from pathlib import Path
import re
import select
import selectors
import signal
import stat
import struct
import subprocess
import sys
import time

PROTOCOL = "openmoot-meeting-clip/1"
CAP = 512 * 1024
AUDIO_CAP = 96 * 1024
AV_CAP = 192 * 1024
AV_PROTOCOL = "openmoot-meeting-av/1"
AS_BYTES = 384 * 1024 * 1024
WALL = 5.0
INPUT_WALL = 3.0
TOTAL_WALL = 20
LIBS = ("/usr/lib","/usr/lib64","/lib","/lib64")
TOOLS = {"ffmpeg","ffprobe","bwrap","unshare","prlimit"}
PROFILES = {(320,180,12):24,(640,360,30):60}
OUTPUT = (320,180,12)
STAMP_TOLERANCE = Fraction(1,1000)
FF_VERSION = re.compile(r"[0-9][A-Za-z0-9.+~-]{1,63}\Z")
HEX64 = re.compile(r"[a-f0-9]{64}\Z")
ALIAS = re.compile(r"/etc/alternatives/[A-Za-z0-9][A-Za-z0-9.+_-]{0,100}\Z")
NUMBER = re.compile(r"[0-9]{1,8}(?:\.[0-9]{1,9})?\Z")
RATE = re.compile(r"[0-9]{1,6}/[0-9]{1,6}\Z")

class Unavailable(Exception):
    pass

class Unsupported(Exception):
    pass

def alarm(_signum,_frame):
    raise Unavailable()

def absolute(value):
    if not isinstance(value,str) or not 1<=len(value)<=4096 or not value.startswith("/"):
        raise Unavailable()
    return Path(value).resolve(strict=True)

def approved_file(spec,executable):
    if not isinstance(spec,dict) or set(spec)!={"path","sha256"}:
        raise Unavailable()
    digest=spec["sha256"]
    if not isinstance(digest,str) or not HEX64.fullmatch(digest):
        raise Unavailable()
    path=absolute(spec["path"])
    meta=path.stat()
    if not stat.S_ISREG(meta.st_mode) or meta.st_mode & 0o022 or not 0<meta.st_size<=32*1024*1024:
        raise Unavailable()
    if executable:
        if not (path.is_relative_to("/usr/bin") or path.is_relative_to("/usr/sbin")) or not os.access(path,os.X_OK):
            raise Unavailable()
    elif not path.is_relative_to("/usr/lib"):
        raise Unavailable()
    with path.open("rb") as file:
        actual=hashlib.file_digest(file,"sha256").hexdigest()
    if actual!=digest:
        raise Unavailable()
    return str(path)

def read_config(path):
    file=absolute(path)
    mode=file.stat().st_mode
    if not stat.S_ISREG(mode) or mode & 0o022:
        raise Unavailable()
    with file.open("rb") as handle:
        raw=handle.read(16385)
    if len(raw)>16384:
        raise Unavailable()
    records=json.loads(raw)
    if not isinstance(records,dict) or set(records)!={"version","tools","distro_library_aliases"}:
        raise Unavailable()
    version=records["version"]
    if not isinstance(version,str) or not FF_VERSION.fullmatch(version):
        raise Unavailable()
    entries=records["tools"]
    if not isinstance(entries,dict) or set(entries)!=TOOLS:
        raise Unavailable()
    paths={key:approved_file(val,True) for key,val in entries.items()}
    entries=records["distro_library_aliases"]
    aliases={}
    if not isinstance(entries,list) or len(entries)>4:
        raise Unavailable()
    for item in entries:
        if not isinstance(item,dict) or set(item)!={"sandbox_path","file"}:
            raise Unavailable()
        dest=item["sandbox_path"]
        if not isinstance(dest,str) or not ALIAS.fullmatch(dest) or dest in aliases:
            raise Unavailable()
        aliases[dest]=approved_file(item["file"],False)
    return version,paths,aliases

def sandbox(paths,aliases,tool,status_fd,output_cap=CAP):
    args=[paths["prlimit"],f"--as={AS_BYTES}:{AS_BYTES}","--cpu=2:2","--nofile=32:32",
          "--core=0:0","--stack=1048576:1048576",f"--fsize={output_cap}:{output_cap}","--",
          paths["unshare"],"--user","--map-root-user","--net",paths["bwrap"],
          "--unshare-user","--unshare-pid","--unshare-ipc","--unshare-uts","--die-with-parent",
          "--new-session","--disable-userns","--clearenv","--setenv","MALLOC_ARENA_MAX","1","--chdir","/",
          "--json-status-fd",str(status_fd)]
    for root in LIBS:
        if Path(root).is_dir():
            args.extend(("--ro-bind",root,root))
    if aliases:
        args.extend(("--dir","/etc","--dir","/etc/alternatives"))
        for dest,source in aliases.items():
            args.extend(("--ro-bind",source,dest))
    exe=paths[tool]
    args.extend(("--ro-bind",exe,exe,"--",exe))
    return args

def memfd(stack,content=None):
    f=stack.enter_context(os.fdopen(os.memfd_create("openmoot-clip",os.MFD_CLOEXEC),"w+b"))
    if content is not None:
        if not 0<len(content)<=CAP:
            raise Unsupported()
        f.write(content)
        f.flush()
        f.seek(0)
    return f

def complete_status(buf,code):
    # Bubblewrap supplies status on a separate channel, not decoder stderr.
    records=[json.loads(line) for line in buf.splitlines() if line]
    return (len(records)==2 and all(isinstance(record,dict) for record in records)
            and type(records[0].get("child-pid")) is int and records[0]["child-pid"]>0
            and records[1]=={"exit-code":code})

def run(paths,aliases,tool,argv,source=None,output=False,input_check=False,meta_cap=24576,output_cap=CAP):
    with ExitStack() as stack:
        given=memfd(stack,source) if source is not None else subprocess.DEVNULL
        target=memfd(stack) if output else subprocess.PIPE
        status_reader,status_writer=os.pipe2(os.O_CLOEXEC)
        status=stack.enter_context(os.fdopen(status_reader,"rb"))
        try:
            p=subprocess.Popen(sandbox(paths,aliases,tool,status_writer,output_cap)+argv,
                               stdin=given,stdout=target,stderr=subprocess.PIPE,
                               cwd="/",env={},close_fds=True,pass_fds=(status_writer,),start_new_session=True)
        finally:
            os.close(status_writer)
        buffers={"status":bytearray(),"diagnostic":bytearray(),"metadata":bytearray()}
        end=time.monotonic()+WALL
        def bounded_failure():
            if input_check:
                # No completed trusted envelope or no evidence the process
                # was launched is infrastructure, not user media rejection.
                if buffers["status"].startswith(b"{") and b'"child-pid"' in buffers["status"]:
                    raise Unsupported()
            raise Unavailable()
        try:
            with selectors.DefaultSelector() as selector:
                reads=[(status,2048,"status"),(p.stderr,4096,"diagnostic")]
                if not output:
                    reads.append((p.stdout,meta_cap,"metadata"))
                for stream,limit,name in reads:
                    os.set_blocking(stream.fileno(),False)
                    selector.register(stream,selectors.EVENT_READ,(limit,name))
                while selector.get_map():
                    left=end-time.monotonic()
                    if left<=0:
                        bounded_failure()
                    for event,_ in selector.select(left):
                        stream=event.fileobj
                        limit,name=event.data
                        buf=buffers[name]
                        try:
                            piece=os.read(stream.fileno(),min(4096,limit+1-len(buf)))
                        except BlockingIOError:
                            continue
                        if not piece:
                            selector.unregister(stream)
                            stream.close()
                            continue
                        buf.extend(piece)
                        if len(buf)>limit:
                            bounded_failure()
            left=end-time.monotonic()
            if left<=0:
                bounded_failure()
            try:
                code=p.wait(timeout=left)
            except subprocess.TimeoutExpired:
                bounded_failure()
            if not complete_status(buffers["status"],code):
                raise Unavailable()
            if code!=0:
                if input_check and code==1:
                    raise Unsupported()
                raise Unavailable()
            if buffers["diagnostic"]:
                if input_check:
                    raise Unsupported()
                raise Unavailable()
            if output:
                size=os.fstat(target.fileno()).st_size
                if not 0<size<=output_cap:
                    raise Unavailable()
                target.seek(0)
                clean=target.read(output_cap+1)
                if len(clean)!=size:
                    raise Unavailable()
                return clean
            return bytes(buffers["metadata"])
        finally:
            if p.returncode is None:
                try:
                    os.killpg(p.pid,signal.SIGKILL)
                except ProcessLookupError:
                    pass
                p.wait()
            for h in (p.stdout,p.stderr):
                if h is not None and not h.closed:
                    h.close()

def stdin_clip():
    data=bytearray()
    end=time.monotonic()+INPUT_WALL
    while len(data)<=CAP:
        wait=end-time.monotonic()
        if wait<=0 or not select.select([0],[],[],wait)[0]:
            raise Unavailable()
        buffer=os.read(0,min(65536,CAP+1-len(data)))
        if not buffer:
            if not data:
                raise Unsupported()
            return bytes(data)
        data.extend(buffer)
    raise Unsupported()

def ebml_vint(data,i,end,width_limit,value):
    if i>=end or data[i]==0:
        raise Unsupported()
    lead=data[i]
    mask,width=128,1
    while not lead & mask:
        width+=1
        mask >>= 1
    if width>width_limit or i+width>end:
        raise Unsupported()
    number=int.from_bytes(data[i:i+width],"big")
    if value:
        max_value=(1<<(7*width))-1
        number &= max_value
        if number==max_value:
            raise Unsupported() # unknown-length EBML header/children are not admitted
    return number,i+width

def webm_header(data):
    # Restrict the confusing matroska/webm alias using only a 1 KiB,
    # non-recursive EBML header check. Never inspect tracks/frames here.
    if data[:4]!=b"\x1a\x45\xdf\xa3":
        raise Unsupported()
    length,i=ebml_vint(data,4,min(len(data),1024),8,True)
    end=i+length
    if not i<end<=min(1024,len(data)):
        raise Unsupported()
    found=False
    while i<end:
        identifier,i=ebml_vint(data,i,end,4,False)
        size,i=ebml_vint(data,i,end,8,True)
        if i+size>end:
            raise Unsupported()
        if identifier==0x4282:
            if found or size!=4 or data[i:i+size]!=b"webm":
                raise Unsupported()
            found=True
        i+=size
    if not found:
        raise Unsupported()

def rational(value):
    if not isinstance(value,str) or not RATE.fullmatch(value):
        raise Unsupported()
    try:
        return Fraction(value)
    except ZeroDivisionError as exc:
        raise Unsupported() from exc

def timestamp(value):
    if not isinstance(value,str) or not NUMBER.fullmatch(value):
        raise Unsupported()
    return Fraction(value)

def stream_receipt(paths,aliases,data,input_check):
    args=["-v","error","-max_alloc","16777216","-protocol_whitelist","fd","-format_whitelist","matroska,webm",
          "-codec_whitelist","vp8","-max_streams","1","-max_pixels","230400","-threads","1",
          "-err_detect","explode","-f","webm","-fd","0","-count_frames","-show_chapters",
          "-show_frames","-show_entries",
          "stream=codec_type,codec_name,width,height,pix_fmt,nb_read_frames,r_frame_rate,avg_frame_rate:stream_tags:"
          "format=format_name,duration:format_tags:chapter=id:"
          "frame=media_type,width,height,pix_fmt,best_effort_timestamp_time",
          "-of","json","fd:"]
    raw=run(paths,aliases,"ffprobe",args,data,input_check=input_check)
    try:
        result=json.loads(raw)
        streams=result["streams"]
        frames=result["frames"]
        fmt=result["format"]
        if len(streams)!=1 or result.get("chapters") or fmt["format_name"]!="matroska,webm":
            raise Unsupported()
        v=streams[0]
        if (v["codec_name"],v["codec_type"],v["pix_fmt"])!=("vp8","video","yuv420p"):
            raise Unsupported()
        shape=(v["width"],v["height"])
        max_frames={(320,180):24,(640,360):60}.get(shape,0)
        if not 1<=len(frames)<=max_frames:
            raise Unsupported()
        count=v.get("nb_read_frames")
        if not isinstance(count,str) or not re.fullmatch(r"[0-9]{1,3}",count) or int(count)!=len(frames):
            raise Unsupported()
        try:
            rate=rational(v["r_frame_rate"])
            profile=(*shape,rate)
            metadata_cfr=profile in PROFILES and rational(v["avg_frame_rate"])==rate
        except (KeyError,Unsupported):
            metadata_cfr=False
        reported=timestamp(fmt["duration"])
        if not 0<reported<=2:
            raise Unsupported()
        stamps=[]
        for frm in frames:
            if (frm["media_type"],frm["width"],frm["height"],frm["pix_fmt"])!=("video",*shape,"yuv420p"):
                raise Unsupported()
            stamps.append(timestamp(frm["best_effort_timestamp_time"]))
        cfr=metadata_cfr and abs(reported-len(frames)/rate)<=STAMP_TOLERANCE and all(
            abs(stamp-i/rate)<=STAMP_TOLERANCE for i,stamp in enumerate(stamps))
        if cfr:
            duration=reported
        elif input_check and shape==(640,360):
            rate=Fraction(30)
            if len(stamps)<2 or stamps[-1]<=stamps[0]:
                raise Unsupported()
            observed=(len(stamps)-1)/(stamps[-1]-stamps[0])
            if not 24<=observed<=35:
                raise Unsupported()
            # Keep a full nominal frame tail as an independent conservative bound.
            duration=stamps[-1]+1/rate
            if not 0<=stamps[0]<=STAMP_TOLERANCE or not 0<duration<=2:
                raise Unsupported()
            if abs(reported-duration)>Fraction(1,15):
                raise Unsupported()
            if any(not Fraction(1,100)<=b-a<=Fraction(7,100) for a,b in zip(stamps,stamps[1:])):
                raise Unsupported()
        else:
            raise Unsupported()
        if not input_check:
            if profile!=OUTPUT:
                raise Unsupported()
            clean_tags=lambda v:{key.lower() for key in v.get("tags",{})}
            if clean_tags(fmt)-{"encoder"} or clean_tags(v)-{"encoder","duration"}:
                raise Unsupported()
        return duration
    except (ValueError,TypeError,AttributeError,KeyError) as error:
        if input_check:
            raise Unsupported() from error
        raise Unavailable() from error
    except Unsupported as error:
        if input_check:
            raise
        raise Unavailable() from error

def normalize(paths,aliases,data):
    webm_header(data)
    duration=stream_receipt(paths,aliases,data,True)
    args=["-v","error","-nostdin","-xerror","-max_alloc","16777216","-filter_threads","1",
          "-protocol_whitelist","fd","-format_whitelist","matroska,webm","-codec_whitelist","vp8",
          "-max_streams","1","-max_pixels","230400","-threads","1","-err_detect","explode",
          "-hwaccel","none","-c:v","vp8","-f","webm","-fd","0","-i","fd:",
          "-map","0:v:0","-map_metadata","-1","-map_chapters","-1","-an","-sn","-dn",
          "-vf","scale=320:180:flags=area,fps=12","-pix_fmt","yuv420p",
          "-fflags","+bitexact","-flags:v","+bitexact","-c:v","libvpx","-threads","1",
          "-deadline","realtime","-cpu-used","8","-lag-in-frames","0","-auto-alt-ref","0",
          "-b:v","0","-crf","35","-f","webm","-fd","1","fd:"]
    out=run(paths,aliases,"ffmpeg",args,data,output=True)
    try:
        webm_header(out)
    except Unsupported as error:
        raise Unavailable() from error
    final=stream_receipt(paths,aliases,out,False)
    if abs(duration-final)>Fraction(1,12)+STAMP_TOLERANCE:
        raise Unavailable()
    return out

def audio_wave(data):
    if len(data)<44 or data[:4]!=b"RIFF" or data[8:16]!=b"WAVEfmt " or data[36:40]!=b"data":
        raise Unsupported()
    outer,=struct.unpack_from("<I",data,4)
    fmt,kind,channels,rate,byte_rate,align,bits=struct.unpack_from("<IHHIIHH",data,16)
    size,=struct.unpack_from("<I",data,40)
    if (outer!=len(data)-8 or fmt!=16 or (kind,channels,align,bits)!=(1,1,2,16)
            or rate not in (16000,24000) or byte_rate!=2*rate or size!=len(data)-44 or size%2
            or not rate//10<=size//2<=10*rate):
        raise Unsupported()
    return size//2*(48000//rate)

def verify_audio(paths,aliases,out,expected_samples):
    try:
        webm_header(out)
        args=["-v","error","-max_alloc","16777216","-protocol_whitelist","fd",
              "-format_whitelist","matroska,webm","-codec_whitelist","opus","-max_streams","1",
              "-threads","1","-err_detect","explode","-f","webm","-fd","0",
              "-show_frames","-show_chapters","-show_entries",
              "frame=media_type,nb_samples:stream=codec_name,codec_type,sample_rate,channels:stream_tags:"
              "format=format_name,duration:format_tags:chapter=id","-of","json","fd:"]
        result=json.loads(run(paths,aliases,"ffprobe",args,out,meta_cap=65536))
        streams=result["streams"]
        frames=result["frames"]
        fmt=result["format"]
        if (len(streams)!=1 or result.get("chapters") or not 1<=len(frames)<=501
                or fmt["format_name"]!="matroska,webm"):
            raise Unavailable()
        stream=streams[0]
        if (stream["codec_name"],stream["codec_type"],stream["sample_rate"],stream["channels"])!=("opus","audio","48000",1):
            raise Unavailable()
        clean_tags=lambda node: {key.lower() for key in node.get("tags",{})}
        if clean_tags(fmt)-{"encoder"} or clean_tags(stream)-{"encoder","duration"}:
            raise Unavailable()
        samples=0
        for frame in frames:
            n=frame["nb_samples"]
            if frame["media_type"]!="audio" or type(n) is not int or not 1<=n<=960:
                raise Unavailable()
            samples+=n
        if samples!=expected_samples or abs(timestamp(fmt["duration"])-Fraction(samples,48000))>Fraction(1,50):
            raise Unavailable()
    except (Unsupported,KeyError,TypeError,ValueError,AttributeError) as error:
        raise Unavailable() from error

def normalize_audio(paths,aliases,data):
    expected_samples=audio_wave(data)
    args=["-v","error","-nostdin","-xerror","-max_alloc","16777216","-filter_threads","1",
          "-protocol_whitelist","fd","-format_whitelist","wav","-codec_whitelist","pcm_s16le",
          "-max_streams","1","-threads","1","-err_detect","explode","-f","wav","-fd","0","-i","fd:",
          "-map","0:a:0","-map_metadata","-1","-map_chapters","-1","-vn","-sn","-dn",
          "-ar","48000","-ac","1","-fflags","+bitexact","-flags:a","+bitexact","-c:a","libopus",
          "-threads","1","-application","audio","-frame_duration","20","-vbr","off","-b:a","48000",
          "-f","webm","-fd","1","fd:"]
    out=run(paths,aliases,"ffmpeg",args,data,output=True,output_cap=AUDIO_CAP)
    verify_audio(paths,aliases,out,expected_samples)
    return out


def av_receipt(paths,aliases,body,input_check):
    """Fully decode exactly two admitted streams before and after transcoding."""
    error=Unsupported if input_check else Unavailable
    try:
        webm_header(body)
        entries=("stream=index,codec_type,codec_name,width,height,pix_fmt,r_frame_rate,avg_frame_rate,sample_rate,channels,initial_padding:stream_tags:"
                 "frame=media_type,stream_index,width,height,pix_fmt,best_effort_timestamp_time,nb_samples,channels:"
                 "format=format_name,duration:format_tags:chapter=id")
        args=["-v","error","-max_alloc","16777216","-protocol_whitelist","fd",
              "-format_whitelist","matroska,webm","-codec_whitelist","vp8,opus","-max_streams","2",
              "-max_pixels","64000","-threads","1","-err_detect","explode","-f","webm","-fd","0",
              "-show_frames","-show_chapters","-show_entries",entries,"-of","json","fd:"]
        result=json.loads(run(paths,aliases,"ffprobe",args,body,input_check=input_check,meta_cap=65536))
        frames=result["frames"]
        tracks=result["streams"]
        fmt=result["format"]
        if (len(tracks)!=2 or len({v["index"] for v in tracks})!=2 or result.get("chapters")
                or fmt["format_name"]!="matroska,webm" or not 4<=len(frames)<=125):
            raise error()
        streams={v["codec_type"]:v for v in tracks}
        if set(streams)!={"video","audio"}:
            raise error()
        v,a=streams["video"],streams["audio"]
        if ((v["codec_name"],v["width"],v["height"],v["pix_fmt"])!=("vp8",320,180,"yuv420p")
                or rational(v["r_frame_rate"])!=12 or rational(v["avg_frame_rate"])!=12
                or (a["codec_name"],a["sample_rate"],a["channels"])!=("opus","48000",1)):
            raise error()
        if not input_check:
            tags=lambda item:{key.lower() for key in item.get("tags",{})}
            if tags(fmt)-{"encoder"} or any(tags(track)-{"duration","encoder"} for track in tracks):
                raise error()
        pre_skip=a["initial_padding"]
        if type(pre_skip) is not int or not 0<=pre_skip<=480:
            raise error()
        vstamps=[]
        astamps=[]
        for frm in frames:
            when=timestamp(frm["best_effort_timestamp_time"])
            if frm["media_type"]=="video" and frm["stream_index"]==v["index"]:
                if (frm["width"],frm["height"],frm["pix_fmt"])!=(320,180,"yuv420p"):
                    raise error()
                vstamps.append(when)
            elif frm["media_type"]=="audio" and frm["stream_index"]==a["index"]:
                n=frm["nb_samples"]
                if type(n) is not int or not 1<=n<=960 or frm["channels"]!=1:
                    raise error()
                astamps.append((when,n))
            else:
                raise error()
        if (not 2<=len(vstamps)<=24 or not 2<=len(astamps)<=101
                or astamps[0][1]!=960-pre_skip):
            raise error()
        first_v=vstamps[0]
        first_a=astamps[0][0]
        # The tracked decoder has already accounted for codec delay/discard
        # padding in first/last sample counts. No full in-band frame may be
        # dropped, duplicated, interposed, or time-shifted within either track.
        if (max(first_a,first_v)>Fraction(1,100)
                or any(abs(t-first_v-Fraction(i,12))>STAMP_TOLERANCE for i,t in enumerate(vstamps))):
            raise error()
        samples=0
        for i,(t,n) in enumerate(astamps):
            if ((0<i<len(astamps)-1 and n!=960)
                    or abs(t-first_a-Fraction(samples,48000))>STAMP_TOLERANCE):
                raise error()
            samples+=n
        video=Fraction(len(vstamps),12)
        audio=Fraction(samples,48000)
        decoded_end=max(first_v+video,first_a+audio)
        reported=timestamp(fmt["duration"])
        # Container duration can include mux/Opus tail; decoded limits remain
        # two seconds for each stream. Real presentation timelines may carry
        # at most the narrowly admitted 10ms initial mux offset.
        if (not 4800<=samples<=96000 or abs((first_v+video)-(first_a+audio))>Fraction(1,25)
                or not 0<reported<=2+Fraction(1,50)
                or not -STAMP_TOLERANCE<=reported-decoded_end<=Fraction(1,50)):
            raise error()
        return (len(vstamps),samples,first_v-first_a)
    except (Unsupported,KeyError,TypeError,ValueError,AttributeError) as exc:
        raise error() from exc


def normalize_av(paths,aliases,body):
    initial=av_receipt(paths,aliases,body,True)
    # Fixed demux, decoders, tracks, encoders and fd transport. No seek,
    # duration clamp, shortest rule, generic filter, or scripted metadata.
    args=["-v","error","-nostdin","-xerror","-max_alloc","16777216","-filter_threads","1",
          "-protocol_whitelist","fd","-format_whitelist","matroska,webm","-codec_whitelist","vp8,opus",
          "-max_streams","2","-max_pixels","64000","-threads","1","-err_detect","explode",
          "-hwaccel","none","-c:v","vp8","-c:a","opus","-f","webm","-fd","0","-i","fd:",
          "-map","0:v:0","-map","0:a:0","-map_metadata","-1","-map_chapters","-1","-sn","-dn",
          "-pix_fmt","yuv420p","-fps_mode","passthrough","-ar","48000","-ac","1",
          "-fflags","+bitexact","-flags:v","+bitexact","-flags:a","+bitexact","-c:v","libvpx",
          "-threads","1","-deadline","realtime","-cpu-used","8","-lag-in-frames","0",
          "-auto-alt-ref","0","-b:v","0","-crf","35","-c:a","libopus","-application","audio",
          "-frame_duration","20","-vbr","off","-b:a","48000","-f","webm","-fd","1","fd:"]
    out=run(paths,aliases,"ffmpeg",args,body,output=True,output_cap=AV_CAP)
    verified=av_receipt(paths,aliases,out,False)
    if verified[:2]!=initial[:2] or abs(verified[2]-initial[2])>Fraction(1,100):
        raise Unavailable()
    return out


def main():
    mode=None
    try:
        if sys.platform!="linux":
            raise Unavailable()
        signal.signal(signal.SIGALRM,alarm)
        signal.alarm(TOTAL_WALL)
        if len(sys.argv)!=4 or sys.argv[1] not in ("preflight","normalize","preflight-audio","normalize-audio","preflight-av","normalize-av") or sys.argv[2]!="--config":
            raise Unavailable()
        mode=sys.argv[1]
        version,paths,aliases=read_config(sys.argv[3])
        if mode in ("preflight","preflight-audio","preflight-av"):
            for name in ("ffmpeg","ffprobe"):
                version_out=run(paths,aliases,name,["-version"],meta_cap=8192)
                prefix=f"{name} version {version} ".encode("ascii")
                if not version_out.startswith(prefix):
                    raise Unavailable()
            audio=mode=="preflight-audio"
            codecs=(("ffmpeg","encoder=libopus",b"Encoder libopus "),
                    ("ffmpeg","demuxer=wav",b"Demuxer wav "),
                    ("ffmpeg","decoder=pcm_s16le",b"Decoder pcm_s16le "),
                    ("ffprobe","decoder=opus",b"Decoder opus ")) if audio else (
                    ("ffmpeg","encoder=libvpx",b"Encoder libvpx "),)
            if mode=="preflight-av":
                codecs=(("ffmpeg","encoder=libvpx",b"Encoder libvpx "),
                        ("ffmpeg","encoder=libopus",b"Encoder libopus "),
                        ("ffmpeg","decoder=vp8",b"Decoder vp8 "),
                        ("ffmpeg","decoder=opus",b"Decoder opus "),
                        ("ffprobe","decoder=vp8",b"Decoder vp8 "),
                        ("ffprobe","decoder=opus",b"Decoder opus "))
            for tool,component,expected in codecs+(
                ("ffmpeg","muxer=webm",b"Muxer webm "),
                ("ffprobe","demuxer=webm",b"Demuxer matroska,webm "),
            ):
                help_text=run(paths,aliases,tool,["-hide_banner","-h",component],meta_cap=16384)
                if not help_text.startswith(expected):
                    raise Unavailable()
            protocol=AV_PROTOCOL if mode=="preflight-av" else ("openmoot-meeting-audio/1" if audio else PROTOCOL)
            sys.stdout.write(f'{{"protocol":"{protocol}"}}\n')
        else:
            normalizer={"normalize":normalize,"normalize-audio":normalize_audio,"normalize-av":normalize_av}[mode]
            out=normalizer(paths,aliases,stdin_clip())
            sys.stdout.buffer.write(out)
            sys.stdout.buffer.flush()
        return 0
    except Unsupported:
        mode_name="av" if mode=="normalize-av" else ("audio" if mode and mode.endswith("-audio") else "clip")
        print(f"meeting_{mode_name}_unsupported",file=sys.stderr)
        return 3
    except (Unavailable,OSError,ValueError,TypeError,RecursionError,subprocess.SubprocessError):
        mode_name="av" if mode and mode.endswith("-av") else ("audio" if mode and mode.endswith("-audio") else "clip")
        print(f"meeting_{mode_name}_unavailable",file=sys.stderr)
        return 2
    finally:
        if hasattr(signal,"alarm"):
            signal.alarm(0)

if __name__=="__main__":
    sys.exit(main())
