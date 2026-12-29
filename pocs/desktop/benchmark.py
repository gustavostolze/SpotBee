"""Executa as duas janelas no desktop e mede cada processo com psutil."""
import argparse
from pathlib import Path
from statistics import median
import subprocess
import sys
import threading
import time

import psutil


def measure(binary):
    start = time.monotonic()
    metrics = {}
    with subprocess.Popen(
        [binary, "--benchmark"], stderr=subprocess.PIPE, text=True, errors="replace"
    ) as child:
        watchdog = threading.Timer(35, child.kill)
        watchdog.start()
        try:
            process = psutil.Process(child.pid)
            for line in child.stderr:
                if not line.startswith("benchmark: "):
                    print(line.rstrip(), file=sys.stderr)
                    continue
                _, phase, *args = line.split()
                if phase == "done":
                    if int(args[-1]) < 10:
                        raise RuntimeError("A reprodução não avançou. Confira a saída de áudio.")
                    metrics["atualizações/s"] = int(args[0]) / 5
                    break
                if phase == "idle":
                    metrics["inicialização ms"] = 1000 * (time.monotonic() - start)
                time.sleep(0.65)
                metrics[phase + " CPU %"] = process.cpu_percent(5 if phase == "play" else 3)
                metrics[phase + " RSS MiB"] = process.memory_info().rss / 2**20
            if child.wait() or len(metrics) != 8:
                raise RuntimeError(f"Medição incompleta em {binary}")
        finally:
            watchdog.cancel()
            if child.poll() is None:
                child.kill()
    return metrics


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--runs", type=int, default=3)
    parser.add_argument("--bin-dir", type=Path, default=Path(__file__).parent / "target/release")
    args = parser.parse_args()
    if args.runs < 1:
        parser.error("--runs precisa ser positivo")
    suffix = ".exe" if sys.platform == "win32" else ""
    names = ["egui", "slint"]
    results = {name: [] for name in names}
    for index in range(args.runs):
        for name in names:
            binary = args.bin_dir.resolve() / f"spotibee-{name}{suffix}"
            print(f"{name} {index + 1}/{args.runs}", flush=True)
            row = measure(binary)
            results[name].append(row)
            print({key: round(value, 2) for key, value in row.items()}, flush=True)
        names.reverse()
    print("Medianas                     egui       Slint")
    for metric in results["egui"][0]:
        values = [median(row[metric] for row in rows) for rows in results.values()]
        print(f"{metric:24} {values[0]:8.2f} {values[1]:11.2f}")


if __name__ == "__main__":
    main()
