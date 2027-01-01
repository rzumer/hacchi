"""Prepare an NTSC CAV side for the LD-7000. See README.md for alignment."""

import argparse
import json
import subprocess
import zlib
from fractions import Fraction
from pathlib import Path


RATE = Fraction(30000, 1001)
FFMPEG = ["ffmpeg", "-nostdin", "-v", "error", "-n", "-xerror"]


def samples(frames):
    return round(frames * 48000 / RATE)


def probe(source):
    info = subprocess.check_output([
        "ffprobe", "-v", "error", "-select_streams", "v:0", "-show_entries",
        "stream=avg_frame_rate,width,height,sample_aspect_ratio,start_time",
        "-of", "json", source,
    ])
    streams = json.loads(info)["streams"]
    if not streams:
        raise ValueError("No video track")
    video = streams[0]
    ratio = Fraction(video["avg_frame_rate"]) / RATE
    # Matroska stores the default picture duration in integer nanoseconds.
    stride = round(ratio)
    if stride not in (1, 2) or abs(ratio - stride) > Fraction(1, 1_000_000):
        raise ValueError("Expected 30000/1001 or 60000/1001 pictures per second")

    # JPEGs are displayed with square pixels, including for anamorphic captures.
    sar = video.get("sample_aspect_ratio", "1:1")
    aspect = Fraction(sar.replace(":", "/")) or 1
    width = video["width"] * aspect
    height = video["height"]
    scale = min(1, 720 / width, 480 / height)
    size = f"{round(width * scale)}:{round(height * scale)}"
    return stride, size, video.get("start_time", "0")


def pictures(args, stride, size):
    if args.calibration:
        pattern = (
            f"testsrc2=size=640x480:rate={RATE},"
            "drawbox=x=0:y=160:w=640:h=160:c=black@0.9:t=fill,"
            "drawtext=text='CAV   %{n}':start_number=1:fontsize=72:fontcolor=white:"
            "x=(w-tw)/2:y=(h-th)/2"
        )
        source = ["-f", "lavfi", "-i", pattern]
    else:
        filters = [f"trim=start_frame={args.offset}"]
        if stride == 2:
            filters.append(r"select=not(mod(n\,2))")
        filters.extend([f"scale={size}", "setsar=1"])
        source = ["-i", args.source, "-vf", ",".join(filters)]

    limit = ["-frames:v", str(args.frames)] if args.frames else []
    subprocess.run(FFMPEG + source + [
        "-map", "0:v:0", "-vsync", "0", "-pix_fmt", "yuvj420p", "-q:v", "2", *limit, "%05d.jpg",
    ], cwd=args.output, check=True)
    count = sum(1 for _ in args.output.glob("*.jpg"))
    if count == 0 or (args.frames and count != args.frames):
        raise ValueError(f"Only {count} CAV frames available at this offset")
    if count > 99999:
        raise ValueError("More than 99999 frames. Use --frames to trim the side")
    return count


def audio(args, count, stride, start):
    path = args.output / "audio.pcm"
    length = samples(count)
    if args.calibration:
        # Alternate a short click between left and right every 30 frames.
        with path.open("xb") as file:
            file.truncate(4 * length)
            for frame in range(0, count, 30):
                file.seek(4 * samples(frame))
                file.write((b"\x00\x20\x00\x00" if frame % 60 == 0 else b"\x00\x00\x00\x20") * 48)
    else:
        # Use the first video timestamp as the origin before counting samples.
        offset = samples(Fraction(args.offset, stride))
        filters = (
            f"asetpts=PTS-({start})/TB,aresample=48000:first_pts=0,"
            f"atrim=start_sample={offset}:end_sample={offset + length}"
        )
        subprocess.run(FFMPEG + [
            "-copyts", "-i", args.source, "-map", f"0:a:{args.audio}", "-af", filters,
            "-ac", "2", "-f", "s16le", path,
        ], check=True)
        if path.stat().st_size != 4 * length:
            raise ValueError("Audio ends early. Use --frames to trim the side or --silent")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("output", type=Path, help="new directory for this side")
    source = parser.add_mutually_exclusive_group(required=True)
    source.add_argument("--source", type=Path, help="decoded constant-rate NTSC capture")
    source.add_argument("--calibration", action="store_true", help="generate numbered test frames")
    parser.add_argument("--offset", type=int, help="zero-based source picture index of CAV frame 1")
    parser.add_argument("--frames", type=int, help="number of CAV frames to keep")
    sound = parser.add_mutually_exclusive_group()
    sound.add_argument("--silent", action="store_true", help="omit audio")
    sound.add_argument("--audio", type=int, help="zero-based audio track (default 0)")
    args = parser.parse_args()
    if args.frames is not None and not 1 <= args.frames <= 99999:
        parser.error("--frames must be between 1 and 99999")
    if args.source:
        if args.source.suffix.lower() == ".ldf":
            parser.error("Decode the RF capture first. See README.md")
        if args.offset is None or args.offset < 0:
            parser.error("Specify the source index of frame 1 with --offset")
        if args.audio is None:
            args.audio = 0
        if args.audio < 0:
            parser.error("--audio must be nonnegative")
        args.source = args.source.resolve(strict=True)
        stride, size, start = probe(args.source)
    else:
        if args.offset is not None or args.audio is not None:
            parser.error("--offset and --audio require --source")
        args.frames = args.frames or 300
        stride, size, start = 1, None, None

    args.output.mkdir()
    count = pictures(args, stride, size)
    if not args.silent:
        audio(args, count, stride, start)
    # Identify the side in saved states. Write the manifest last so an
    # interrupted conversion cannot be mistaken for a usable side.
    checksum = 0
    for frame in range(1, count + 1):
        checksum = zlib.crc32((args.output / f"{frame:05d}.jpg").read_bytes(), checksum)
    if not args.silent:
        with (args.output / "audio.pcm").open("rb") as pcm:
            while chunk := pcm.read(1048576):
                checksum = zlib.crc32(chunk, checksum)
    (args.output / "side.ld").write_text(f"HACCHI-LD1 {count} {checksum:08x}\n", encoding="ascii")


if __name__ == "__main__":
    try:
        main()
    except (OSError, ValueError, ZeroDivisionError, subprocess.CalledProcessError) as error:
        raise SystemExit(str(error))
