"""Bancada Linux. Executar na raiz depois do build release, sem saída física."""
import argparse
import array
import contextlib
import fcntl
import math
import os
from pathlib import Path
import resource
import shutil
import sqlite3
import subprocess
import sys
import tempfile
import time


def sink(rate, channels, encoding):
    assert encoding == "FLOAT_LE" and sys.byteorder == "little"
    start = time.monotonic()
    total = peak = 0
    # O ALSA virtual pode preencher todo o pipe antes de iniciar o leitor.
    # Após a primeira leitura, limitar o avanço do escritor a duas páginas.
    bounded = False
    with sys.stdin.buffer as stream:
        while block := os.read(stream.fileno(), 3840 if bounded else 65536):
            if not bounded:
                with contextlib.suppress(OSError):
                    bounded = fcntl.fcntl(stream, fcntl.F_SETPIPE_SZ, 8192) == 8192
            pcm = array.array("f", block)
            if not all(map(math.isfinite, pcm)):
                raise ValueError("PCM não finito")
            peak = max(peak, -min(pcm), max(pcm))
            total += len(block)
            time.sleep(max(0, start + total / (4 * rate * channels) - time.monotonic()))
    assert bounded and 0 < peak < 1
    Path(__file__).with_suffix(".ok").write_text(str(total))
    usage = resource.getrusage(resource.RUSAGE_SELF)
    print("sink", rate, channels, encoding, total, peak, time.monotonic() - start,
          usage.ru_utime + usage.ru_stime, usage.ru_maxrss, file=sys.stderr)


def fixtures(root, release, env, long):
    def run(*args):
        subprocess.run(args, check=True, env=env, stdout=subprocess.DEVNULL)

    def scan(base, path):
        run(release / "spotibee", "--data-dir", base, "scan", path)

    music = root / "sinais"
    music.mkdir()
    for n, (ext, rate) in enumerate(zip(
        ["wav", "wav", "flac", "mp3", "ogg", "m4a", "aac", "wav"],
        [48000, 48000, 96000, 44100, 32000, 44100, 48000, 48000], strict=True
    )):
        seconds = (1 if n == 7 else 4) if long else 7
        run("ffmpeg", "-loglevel", "error", "-f", "lavfi", "-i",
            f"sine=r={rate}:f={440 if n < 2 else 380 + n * 10}:d={seconds}",
            "-ac", "2", music / f"{n}.{ext}")
    scan(root, music)
    with contextlib.closing(sqlite3.connect(root / "library.db")) as db, db:
        ids = [i for i, in db.execute("SELECT id FROM tracks ORDER BY path")]
        assert len(ids) == 8
        db.execute("UPDATE tracks SET replaygain_track_db=3,replaygain_album_db=-4,"
                   "replaygain_track_peak=0.2,replaygain_album_peak=0.35")
        db.executemany("INSERT INTO desktop_queue VALUES(?,?,0,?,NULL,?)",
                       [(i+1, i, track, i) for i, track in enumerate(ids)])
        db.execute("INSERT INTO desktop_session VALUES(1,1,0,0.4,'all',372,0)")
    catalog = root / "catalogo"
    empty = root / "vazio"
    empty.mkdir()
    scan(catalog, empty)
    with contextlib.closing(sqlite3.connect(catalog / "library.db")) as db, db:
        db.executescript("""
          BEGIN;
          WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i+1 FROM n WHERE i<100000)
          INSERT INTO tracks(id,root_id,path,file_size,mtime_ns,content_hash,scan_generation,
                             title,duration_ms,codec,added_at,updated_at)
          SELECT i,1,printf('%06d.wav',i),1,1,'x',1,printf('Faixa %06d',i),1000,'wav',1,1 FROM n;
          INSERT INTO tracks_fts(rowid,title,path) SELECT id,title,path FROM tracks;
          INSERT INTO playback_queue SELECT id-1,id,1 FROM tracks;
          COMMIT;
        """)
    if long:
        paths = root / "cópias"
        paths.mkdir()
        run("ffmpeg", "-loglevel", "error", "-f", "lavfi", "-i",
            "sine=r=48000:f=330:d=0.05", paths / "0.wav")
        run("ffmpeg", "-loglevel", "error", "-f", "lavfi", "-i",
            "sine=r=48000:f=220:d=1", paths / "1.wav")
        for i in range(2, 10000):
            os.link(paths / ("1.wav" if i <= 1000 else "0.wav"), paths / f"{i}.wav")
        for color in ("red", "blue"):
            run("ffmpeg", "-loglevel", "error", "-f", "lavfi", "-i",
                f"color={color}:s=64x64", "-frames:v", "1", root / f"{color}.png")
        shutil.copyfile(root / "red.png", paths / "cover.png")
        print("scanner", (paths / "0.wav").stat().st_size, "x 9000",
              (paths / "1.wav").stat().st_size, "x 1000", flush=True)
    print("sinais", [p.stat().st_size for p in sorted(music.iterdir())], flush=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--release", type=Path, default=Path("target/release"))
    parser.add_argument("--profile", choices=["base", "off", "gain", "eq", "watch",
                                              "all", "pilot", "hour"], required=True)
    args = parser.parse_args()
    base = args.profile == "base"
    release = args.release.resolve()
    with tempfile.TemporaryDirectory(dir="/tmp", prefix="spotibee-") as path:
        root = Path(path)
        driver = root / "driver.py"
        shutil.copyfile(__file__, driver)
        conf = root / "saida.conf"
        conf.write_text('pcm.!default { type file slave.pcm { type null } '
                        f'file "|python3 {driver} %r %c %f" format "raw" }}\n')
        env = dict(os.environ, HOME=path, XDG_CONFIG_HOME=path, XDG_DATA_HOME=path,
                   XDG_CACHE_HOME=path, TMPDIR=path, ALSA_CONFIG_PATH=str(conf))
        binary = root / "ensaio"
        subprocess.run(["rustc", "--edition=2024", "-O", "-Dwarnings", "--extern",
                        f"spotibee_core={release}/libspotibee_core.rlib",
                        f"-Ldependency={release}/deps",
                        *(f"-Ldependency={p}" for p in release.glob("build/*/*/out")),
                        *(["--cfg", "base"] if base else []),
                        Path(__file__).with_name("ensaio.rs"), "-o", binary], check=True)
        long = args.profile in ("pilot", "hour")
        fixtures(root, release, env, long)
        subprocess.run([binary, args.profile], cwd=root, env=env, check=True,
                       timeout=3750 if long else 30)
        assert int(driver.with_suffix(".ok").read_text()) > 0
        with contextlib.closing(sqlite3.connect(root / "library.db")) as db:
            assert db.execute("PRAGMA integrity_check").fetchone() == ("ok",)
            assert not db.execute("PRAGMA foreign_key_check").fetchall()
            print("session", db.execute("SELECT * FROM desktop_session").fetchone())


if __name__ == "__main__":
    if len(sys.argv) == 4 and sys.argv[1].isdigit():
        sink(int(sys.argv[1]), int(sys.argv[2]), sys.argv[3])
    else:
        main()
