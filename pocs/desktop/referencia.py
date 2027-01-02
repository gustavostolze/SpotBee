"""Linux. Execute com o diretório release e um destino novo. Somente dados descartáveis."""

import json
import math
import os
from pathlib import Path
import re
import sqlite3
import statistics
import subprocess as sp
import sys
import tempfile
import time

import dbus
import psutil


SCALE = float(os.getenv("SPOTBEE_SCALE", "1"))


def pixels(value):
    return round(value * SCALE)


def run(*args):
    return sp.check_output(list(map(str, args)), timeout=20, text=True).strip()


def seed(root, binaries):
    def cli(*args):
        run(binaries / "spotibee", "--data-dir", root, *args)

    music = root / "Música"
    music.mkdir()
    for i, title in enumerate(["A luz do cais", "Amanhã cedo", "Ar de março", "Clara Vale",
                               "Areia fina", "As curvas da serra", "Azul profundo", "Brisa"]):
        folder = music / str(i)
        folder.mkdir()
        signal = "anullsrc=r=48000:cl=stereo"
        if os.getenv("SPOTBEE_STAGE"):
            signal = "aevalsrc=sin(2*PI*440*t)*(0.52+0.46*sin(0.21*t)*cos(0.57*t)):s=48000"
        run("ffmpeg", "-loglevel", "error", "-f", "lavfi", "-i", signal,
            "-t", 150, "-metadata", f"title={title}", "-metadata", f"album=Mar {i}",
            "-metadata", f"artist={['Ana Porto', 'Clara Vale', 'Duo Boreal'][i % 3]}",
            folder / "silencio.flac")
        if os.getenv("SPOTBEE_AUDIT"):
            gallery = Path(__file__).resolve().parents[2] / "crates/spotibee-desktop/assets/gallery"
            node = (4120, 4132, 4142, 4153, 4172, 4181, 4189, 4203)[i]
            (folder / "cover.png").write_bytes((gallery / f"{node}.png").read_bytes())
        elif i < 6:
            run("ffmpeg", "-loglevel", "error", "-f", "lavfi", "-i",
                f"color=c={['seagreen', 'coral', 'indigo', 'steelblue'][i % 4]}:s=240x240",
                "-frames:v", 1, folder / "cover.png")
        if i == 7 and os.getenv("SPOTBEE_TEST_ERRORS"):
            (folder / "cover.png").write_bytes(b"invalida")
    if os.getenv("SPOTBEE_PAGES"):
        for number in range(9, 58):
            run("ffmpeg", "-loglevel", "error", "-i", music / "0" / "silencio.flac",
                "-codec", "copy", "-metadata", f"title=Sintética {number:03}",
                music / f"{number}.flac")
    cli("scan", music)
    if os.getenv("SPOTBEE_WATCH"):
        removable = root / "Unidade externa – ação"
        removable.mkdir()
        cli("scan", removable)
    if os.getenv("SPOTBEE_CONFLICT"):
        cli("eq", "create", "Fone")
    rule = root / "regra.json"
    rule.write_text('{"version":1,"rule":"never_played"}')
    if os.getenv("SPOTBEE_RULE"):
        rule.write_text(json.dumps({"version": 1, "limit": 100, "rule": {"all": [
            {"text": ["genre", {"eq": "Rock"}]},
            {"number": ["rating", {"ge": 4}]},
            {"time": ["last_played", {"older_days": 60}]}
        ]}}))
        cli("smart", "create", "Redescobertas", rule)
    else:
        cli("smart", "create", "Nunca tocadas", rule)
    with sqlite3.connect(root / "library.db") as db:
        ids = [row[0] for row in db.execute("SELECT id FROM tracks ORDER BY title")]
        assert len(ids) == (57 if os.getenv("SPOTBEE_PAGES") else 8)
        ids = ids[:8]
        if os.getenv("SPOTBEE_RULE"):
            db.execute("INSERT INTO genres VALUES(1,'Rock','rock')")
            db.execute("INSERT INTO track_genres SELECT id,1,0 FROM tracks")
            db.execute("UPDATE tracks SET rating=80,last_played_at=1 WHERE id<=5")
            db.execute("UPDATE tracks SET rating=79,last_played_at=1 WHERE id=6")
        if os.getenv("SPOTBEE_TEST_ERRORS"):
            db.execute("INSERT INTO library_roots(path,added_at) VALUES (?,0)", (str(root / "USB"),))
        for i, name in enumerate(["Fim de tarde", "Foco", "Na estrada", "Jazz à noite",
                                  "Indie Brasil", "Manhã leve", "Acústico"], 2):
            db.execute("INSERT INTO playlists(id,name,created_at,updated_at) VALUES(?,?,0,0)", (i, name))
            db.execute("INSERT INTO home_shortcuts(kind,entity,pinned) VALUES('playlist',?,?)", (i, i))
            for pos, track in enumerate([ids[i - 2], ids[i - 1], ids[i - 2]]):
                db.execute("INSERT INTO playlist_tracks(playlist_id,position,track_id,added_at) VALUES(?,?,?,0)",
                           (i, pos, track))
        if os.getenv("SPOTBEE_AUDIT"):
            # Arte oficial somente na base de demonstração, vinculada pela ordem do roteiro.
            db.execute("INSERT INTO playlists(id,name,created_at,updated_at) VALUES(9,'Na pista',0,0)")
            db.execute("INSERT INTO home_shortcuts(kind,entity,pinned) VALUES('playlist',9,9)")
            db.execute("UPDATE home_shortcuts SET pinned=NULL WHERE kind='favorites'")
            db.execute("UPDATE playlist_tracks SET added_at=1700000000")
            db.execute("UPDATE tracks SET rating=100-10*((id-1)%4)")
            for i in range(8):
                db.execute("""UPDATE playlists SET artwork_id=(SELECT artwork_id FROM tracks WHERE path=?)
                              WHERE id=?""", (str(music / str(i) / "silencio.flac"), i+2))
            assert db.execute("SELECT count(DISTINCT artwork_id) FROM playlists").fetchone() == (8,)
        for pos, track in enumerate(ids):
            db.execute("INSERT INTO desktop_queue VALUES(?,?,0,?,NULL,?)", (21 + pos, pos, track, pos))
        db.execute("INSERT INTO desktop_session VALUES(1,21,135000,0,'one',NULL,0)")


def scale_catalog(root):
    with sqlite3.connect(root / "library.db") as db:
        db.executescript("""
            WITH RECURSIVE seq(n) AS (VALUES(9) UNION ALL SELECT n+1 FROM seq WHERE n<100000)
            INSERT INTO tracks(id,root_id,path,file_size,mtime_ns,content_hash,scan_generation,
                               title,duration_ms,codec,added_at,updated_at)
            SELECT n,1,printf('catalogo/%06d.flac',n),1,1,n,1,printf('Sintética %06d',n),
                   150000,'flac',1,1 FROM seq;
            INSERT INTO desktop_queue SELECT id+20,id-1,0,id,NULL,id-1 FROM tracks WHERE id>8;
        """)
        assert db.execute("SELECT COUNT(*) FROM desktop_queue").fetchone() == (100000,)


def scroll_catalog(root, binaries, count):
    if count not in (100, 128):
        raise ValueError("Use 100 ou 128 capas")
    music = root / "Rolagem"
    music.mkdir()
    run("ffmpeg", "-loglevel", "error", "-f", "lavfi", "-i", "testsrc2=size=160x160:rate=1",
        "-frames:v", count, music / "%03d.png")
    for i in range(1, count + 1):
        album = music / f"{i:03d}"
        album.mkdir()
        (music / f"{i:03d}.png").rename(album / "cover.png")
        run("ffmpeg", "-loglevel", "error", "-i", root / "Música/0/silencio.flac",
            "-c:a", "copy", "-metadata", f"album=Disco {i:03d}",
            "-metadata", f"title=Teste {i:03d}", album / "silencio.flac")
    run(binaries / "spotibee", "--data-dir", root, "scan", music)
    with sqlite3.connect(root / "library.db") as db:
        distinct = db.execute("""SELECT count(DISTINCT coalesce(t.artwork_id, a.artwork_id))
            FROM tracks t LEFT JOIN albums a ON t.album_id=a.id WHERE t.title LIKE 'Teste %'""").fetchone()
        assert distinct == (count,), distinct


def scroll_sample(process, trace, output, count):
    accessibility("Músicas")
    time.sleep(0.5)
    run("xdotool", "mousemove", 580, 450)
    for iteration in range(6):
        start = trace.stat().st_size
        process.cpu_percent()
        for direction in (5, 4):
            run("xdotool", "click", "--repeat", 160, "--delay", 12, direction)
            time.sleep(0.35)
            if direction == 5 and iteration == 0:
                run("ffmpeg", "-loglevel", "error", "-f", "x11grab", "-video_size", "1280x800",
                    "-i", os.environ["DISPLAY"], "-frames:v", 1, output / "rolagem.png")
        cpu = process.cpu_percent()
        with trace.open("rb") as log:
            log.seek(start)
            raw = re.sub(rb"\x1b\[[0-9;]*m", b"", log.read())
        samples = sorted(map(int, re.findall(rb"draw_us=(\d+)", raw)))
        if not samples and os.getenv("SPOTBEE_CONTROL"):
            print(json.dumps(dict(covers=count, iteration=iteration, cpu=cpu,
                                  rss=process.memory_info().rss)), flush=True)
            continue
        assert samples, raw[:200]
        print(json.dumps(dict(covers=count, iteration=iteration, draws=len(samples),
                              median_us=statistics.median(samples),
                              p95_us=samples[math.ceil(len(samples)*0.95)-1],
                              p99_us=samples[math.ceil(len(samples)*0.99)-1],
                              cpu=cpu, rss=process.memory_info().rss)), flush=True)


def accessibility(target=None):
    session = dbus.SessionBus().get_object("org.a11y.Bus", "/org/a11y/bus")
    bus = dbus.bus.BusConnection(session.GetAddress(dbus_interface="org.a11y.Bus"))

    matches = []

    def read(name, path):
        node = bus.get_object(name, path, introspect=False)
        interface = dbus.Interface(node, "org.a11y.atspi.Accessible")
        label = node.Get("org.a11y.atspi.Accessible", "Name", dbus_interface="org.freedesktop.DBus.Properties")
        if target and label == target and int(interface.GetRole()) != 29:
            component = dbus.Interface(node, "org.a11y.atspi.Component")
            x, y, w, h = map(int, component.GetExtents(dbus.UInt32(0)))
            if w > 0 and h > 0:
                matches.append((x + w // 2, y + h // 2))
            return None
        return [int(interface.GetRole()), label, list(interface.GetState()),
                [read(*child) for child in interface.GetChildren()]]

    for _ in range(3):
        try:
            result = read("org.a11y.atspi.Registry", "/org/a11y/atspi/accessible/root")
            if target == "Próxima":
                # Excluir o transporte e falhar antes de clicar fora do diálogo.
                matches = [(x, y) for x, y in matches if pixels(430) < x < pixels(850)
                           and pixels(50) < y < pixels(700)]
                assert len(matches) == 1, matches
            if matches:
                run("xdotool", "mousemove", *matches[-1], "click", 1, "mousemove", 1, 1)
                return
            if target and result[3]:
                raise RuntimeError(f"Controle ausente: {target}")
            if result[3]:
                return json.dumps(result, ensure_ascii=False)
        except dbus.DBusException as error:
            print(error, file=sys.stderr)
        time.sleep(0.2)
    raise RuntimeError("Árvore AT-SPI indisponível")


def silent_orca(output):
    # O backend keyfile e os sockets são exclusivos do diretório descartável.
    os.environ.update(GSETTINGS_BACKEND="keyfile", XDG_SESSION_TYPE="x11",
                      PULSE_SERVER="unix:/nonexistent", SPEECHD_ADDRESS="unix_socket:/nonexistent")
    for schema, key in (("Speech", "enable"), ("Sound", "enabled")):
        path = f"org.gnome.Orca.{schema}:/org/gnome/orca/default/{schema.lower()}/"
        run("gsettings", "set", path, key, "false")
        assert run("gsettings", "get", path, key) == "false"
    return sp.Popen(["orca", "--debug-file", output / "orca.log"])


def keyboard():
    def focus(node):
        if node[2][0] & (1 << 12):
            return node[1]
        for child in node[3]:
            result = focus(child)
            if result is not None:
                return result
        return None

    def current():
        return focus(json.loads(accessibility()))

    def key(name):
        run("xdotool", "key", name)
        time.sleep(0.13)
        label = current()
        print(name, repr(label), flush=True)
        return label

    def activate(target):
        label = current()
        for _ in range(90):
            if label == target:
                return key("Return")
            label = key("Tab")
        raise AssertionError(f"Foco inacessível: {target}")

    key("ctrl+f")
    activate("Filtros e visualização")
    for name in ("Gênero", "Ano", "Avaliação", "Formato", "Personalizar colunas"):
        label = name if name == "Personalizar colunas" else f"{name} · {'Todas' if name == 'Avaliação' else 'Todos'}  ›"
        assert activate(label) == "Voltar", name
        assert key("Escape" if name == "Ano" else "Return") == label, name
    assert key("Escape") == "Filtros e visualização"


def audit(width):
    """Preserva a rodada 2 e acrescenta as cenas de reprodução da revisão 37."""
    if os.getenv("SPOTBEE_STAGE"):
        stages = [("inicio", None)]
        if width == 1280:
            stages += [("capas", "@Alternar capas das playlists"),
                       ("lista", "@Alternar capas das playlists"),
                       ("imersivo", "@Reprodução em tela cheia"), ("voltar", "Escape")]
        else:
            stages += [("menu", "@Biblioteca"), ("capas", "@Capas"), ("lista", "Escape")]
        stages += [("player", "@Abrir reprodução na janela"),
                  ("volume", "@Volume"), ("fechar-volume", "Escape")]
        if width == 1280:
            stages += [("mini", "@Fixar no topo"), ("mini-volume", "@Volume"),
                       ("fechar-mini", "Escape"), ("restaurado", "@Desafixar")]
        stages += [("biblioteca", "Escape"), ("musicas", "@Músicas")]
        if width == 1280:
            stages += [("zoom", (290, 194)), ("retorno", "Escape")]
        stages += [("artistas", "@Artistas"), ("artista", "@Ana Porto · 3 faixa(s)")]
        return stages
    stages = [("inicio", None), ("opcoes", "F10"), ("criar", "@Nova playlist"),
              ("fechar", "Escape"), ("musicas", "@Músicas")]
    if width != 768:
        stages += [("filtros", "@Filtros e visualização"), ("sair", "Escape")]
    if width == 1280:
        stages += [("fila", "@Fila de reprodução"), ("menu-fila", "@Filtros e visualização"),
                   ("voltar", "Escape"), ("artistas", "@Artistas"),
                   ("artista", "@Ana Porto · 3 faixa(s)")]
    stages += [("home", "@Início"), ("playlist", "@Fim de tarde"),
               ("editar", "@Editar playlist")]
    if width == 1280:
        stages += [("fechar-editor", "Escape"), ("primeira", (351, 191)),
                   ("selecao", "ctrl+a"), ("lote", "shift+F10")]
    return stages


def variants(width):
    stages = [("musicas", "@Músicas")]
    menu = "@Filtros e visualização"

    def modes(context, selected=False):
        if selected:
            stages.append((context + "-selecao", "ctrl+a"))
        for mode in ("Lista", "Compacta", "Grade"):
            key = context + "-" + mode.lower()
            stages.extend([(key + "-menu", menu), (key, "@" + mode)])

    if width < 1280:
        modes("media" if width == 900 else "minima", True)
    else:
        modes("musicas", True)
        stages.append(("abrir-fila", "@Fila de reprodução"))
        modes("fila")
        stages.extend([("artistas", "@Artistas"), ("artista", "@Ana Porto · 3 faixa(s)")])
        modes("artista", True)
        stages.extend([("inicio", "@Início"), ("playlist", "@Fim de tarde")])
        modes("playlist")
        modes("lote", True)
    return stages


def verify_variants(output, width, iteration):
    """Compare a ordem e a seleção das linhas visíveis, inclusive a repetição A/B/A."""
    def tracks(node):
        role, label, state, children = node
        if role == 62 and label.endswith((" · Ana Porto", " · Clara Vale", " · Duo Boreal")):
            yield label, bool(state[0] & (1 << 20))  # AT_SPI_STATE_SELECTED
        for child in children:
            yield from tracks(child)

    def selected_modes(node):
        role, label, state, children = node
        if role == 62 and label in ("Lista", "Compacta", "Grade") and state[0] & (1 << 20):
            yield label
        for child in children:
            yield from selected_modes(child)

    for stage, _ in variants(width):
        if not stage.endswith("-lista"):
            continue
        context = stage.removesuffix("-lista")
        prefix = f"{width}-{iteration}-{context}-"
        results = []
        for mode in ("lista", "compacta", "grade"):
            tree = (output / f"{prefix}{mode}.json").read_text()
            if context == "fila":
                menu = (output / f"{prefix}{mode}-menu.json").read_text()
                assert "Informações da faixa" in menu and "Remover da fila · 1" in menu
                # A captura do menu antecede o clique e ainda indica o modo anterior.
                previous = {"lista": "Grade", "compacta": "Lista", "grade": "Compacta"}
                assert list(selected_modes(json.loads(menu))) == [previous[mode]], prefix
                assert all(f'"{option}"' in menu for option in previous.values())
            assert "Colunas e densidade" not in tree and "Linhas compactas" not in tree
            rows = list(tracks(json.loads(tree)))
            assert rows and all(selected == (context != "playlist") for _, selected in rows), (prefix, rows)
            results.append(rows)
        longest = max(results, key=len)
        assert all(rows == longest[:len(rows)] for rows in results), (prefix, results)
        if context in ("lote", "playlist"):
            assert len(longest) == 3 and longest[0] == longest[2] != longest[1]
        print(prefix, "linhas visíveis", *(len(rows) for rows in results), flush=True)


def observe(root, binaries, output, width, height, iteration):
    def mpris(method, *args):
        return run("gdbus", "call", "--session", "--dest", "org.mpris.MediaPlayer2.spotibee",
                   "--object-path", "/org/mpris/MediaPlayer2", "--method", method, *args)

    def click(x, y):
        run("xdotool", "mousemove", pixels(x), pixels(y), "click", 1, "mousemove", 1, 1)

    start = time.monotonic()
    covers = int(os.getenv("SPOTBEE_SCROLL", "0"))
    trace = output / "desenho.log"
    if covers:
        os.environ["RUST_LOG"] = "warn,spotbee::ui=trace"
    with (trace if covers else Path(os.devnull)).open("ab") as stream:
        app = sp.Popen([binaries / "spotibee-desktop", "--data-dir", root],
                       stderr=stream if covers else None)
    try:
        window = run("xdotool", "search", "--sync", "--onlyvisible", "--name", "Spot(i?b|B)ee").splitlines()[0]
        elapsed = time.monotonic() - start
        run("xdotool", "windowsize", window, pixels(width), pixels(height), "windowfocus", window)
        time.sleep(1)
        process = psutil.Process(app.pid)
        process.cpu_percent()
        time.sleep(1)
        cpu = process.cpu_percent()
        status = Path(f"/proc/{app.pid}/status").read_text().splitlines()
        peak = next(int(line.split()[1]) * 1024 for line in status if line.startswith("VmHWM:"))
        print(json.dumps(dict(binary=str(binaries), peak=peak, read_bytes=process.io_counters().read_bytes,
                              width=width, scale=SCALE, iteration=iteration, window_ms=round(1000 * elapsed),
                              cpu=cpu, rss=process.memory_info().rss,
                              threads=process.num_threads(), fds=process.num_fds())), flush=True)
        if covers:
            scroll_sample(process, trace, output, covers)
        elif os.getenv("SPOTBEE_KEYBOARD"):
            keyboard()
        elif iteration < 2 and not os.getenv("SPOTBEE_PAIR"):
            stages = [("inicio", None), ("musicas", (34, 198 if width == 1280 and os.getenv("SPOTBEE_NEW") else 143)),
                      ("item", (356 if width == 1280 else 204, 233))]
            if os.getenv("SPOTBEE_NEW"):
                stages += [("detalhes", "alt+Return"), ("filtros", (236 if width == 1280 else 104, 149))]
            if os.getenv("SPOTBEE_FILTERS"):
                for stage, label in [("genero", "Gênero · Todos  ›"), ("ano", "Ano · Todos  ›"),
                                     ("nota", "Avaliação · Todas  ›"), ("formato", "Formato · Todos  ›"),
                                     ("colunas", "Personalizar colunas")]:
                    stages.extend([(stage, "@" + label), ("voltar-" + stage, "@Voltar")])
            if os.getenv("SPOTBEE_VIEWS"):
                stages += [("grade", "@Grade"), ("modo", "@Filtros e visualização"),
                           ("compacta", "@Compacta"), ("artistas", "@Artistas"),
                           ("home", "@Início"), ("playlist", "@Fim de tarde"),
                           ("editar", "@Editar playlist")]
            stages.append(("fila", (width - (238 if width < 600 else 250), height - (117 if width < 900 else 49))))
            if os.getenv("SPOTBEE_EDITORS"):
                stages += [("audio", "@Áudio"), ("ganho", "@ReplayGain"),
                           ("eq", "@Equalizador"), ("presets", "@Presets"),
                           ("opcoes", "Escape F10"), ("criar", "@Nova playlist"),
                           ("galeria", "@Ilustrações do SpotBee"), ("capa", "@Foco"),
                           ("opcoes2", "Escape F10"), ("inteligente", "@Nova playlist inteligente"),
                           ("previa", "@Ver prévia")]
            if os.getenv("SPOTBEE_BATCH"):
                stages = [("artistas", "@Artistas"), ("artista", "@Ana Porto · 3 faixa(s)"),
                          ("home", "@Início"), ("playlist", "@Fim de tarde"),
                          ("primeira", (351, 191)), ("selecao", "ctrl+a"),
                          ("lote", "shift+F10")]
            if os.getenv("SPOTBEE_EDGES"):
                stages = [("inicio", None), ("musicas", "@Músicas")]
            if os.getenv("SPOTBEE_VARIANTS"):
                stages = variants(width)
            if os.getenv("SPOTBEE_COVER"):
                stages = [("opcoes", "F10"), ("criar", "@Nova playlist"),
                          ("galeria", "@Ilustrações do SpotBee"), ("capa", "@Foco"),
                          ("nome", "@Nome da playlist"), ("texto", "s o l"),
                          ("descricao", "@Descrição"), ("detalhe", "m a r"),
                          ("salva", "@Criar")]
            if os.getenv("SPOTBEE_CONFLICT"):
                stages = [("audio", "@Áudio"), ("presets", "@Presets"), ("fone", "@Fone"),
                          ("campo", "@Nome do preset ou da cópia"), ("rascunho", "ctrl+a c o p i a"),
                          ("duplicar", "@Duplicar"), ("nome", "@Nome do preset ou da cópia"),
                          ("editar", "ctrl+a n o v o"), ("conflito", "@Renomear"),
                          ("inicio", "Escape"), ("smart", "@Inteligente · Nunca tocadas"),
                          ("regra", "@Editar regra"), ("previa", "@Ver prévia"),
                          ("obsoleta", "@Salvar regra")]
            if os.getenv("SPOTBEE_MOSAIC"):
                stages = [("playlist", "@Fim de tarde"), ("editando", "@Editar playlist"),
                          ("galeria", "@Ilustrações do SpotBee"), ("arte", "@Foco"),
                          ("salvar", "@Salvar"), ("editar", "@Editar playlist"),
                          ("automatica", "@Restaurar mosaico"), ("cancelar", "@Cancelar")]
            if os.getenv("SPOTBEE_PAGES"):
                stages = [("inteligente", "@Inteligente · Nunca tocadas"),
                          ("regra", "@Editar regra"), ("nome", "@Nome"),
                          ("texto", "ctrl+a f i x a"), ("primeira", "@Ver prévia"),
                          ("baixo1", None), ("segunda", "@Próxima"),
                          ("baixo2", None), ("terceira", "@Próxima"),
                          ("baixo3", None), ("quarta", "@Próxima"),
                          ("baixo4", None), ("congelar", "@Criar cópia comum")]
            if os.getenv("SPOTBEE_RULE"):
                stages = [("redescobertas", "@Inteligente · Redescobertas"),
                          ("editar", "@Editar regra"), ("fim", None), ("previa", "@Ver prévia")]
            if os.getenv("SPOTBEE_WATCH"):
                stages = [("opcoes", "F10"), ("pastas", "@Monitorar pastas")]
                if iteration == 0:
                    stages += [("ativar", "@" + str(root / "Música")),
                               ("fechar", "Escape Escape"), ("atualizar", "F5")]
            if os.getenv("SPOTBEE_AUDIT"):
                stages = audit(width)
            for stage, point in stages:
                if stage in ("imersivo", "voltar") and os.getenv("SPOTBEE_STAGE"):
                    # Xvfb sem gerenciador de janelas. Simular somente a geometria.
                    w, h = (1600, 900) if stage == "imersivo" else (width, height)
                    run("xdotool", "windowsize", window, pixels(w), pixels(h))
                    time.sleep(0.35)
                if stage == "fim" or stage.startswith("baixo"):
                    run("xdotool", "mousemove", pixels(785), pixels(554), "click", "--repeat", 7, "--delay", 45, 5)
                if stage == "conflito":
                    run(binaries / "spotibee", "--data-dir", root, "eq", "rename", 2, 1, "externo")
                if stage == "obsoleta":
                    run(binaries / "spotibee", "--data-dir", root, "smart", "rename", 1, 1, "externa")
                if stage == "filtros" and width < 1280:
                    run("xdotool", "key", "Escape")
                    time.sleep(0.4)
                if stage == "fila" and not os.getenv("SPOTBEE_AUDIT"):
                    run("xdotool", "key", "Escape")
                    time.sleep(0.3)
                if isinstance(point, str):
                    if point.startswith("@"):
                        accessibility(point[1:])
                    else:
                        for key in point.split():
                            run("xdotool", "key", key)
                            time.sleep(0.25)
                elif point and not (stage == "fila" and "Informações da faixa" in accessibility()):
                    click(*point)
                time.sleep(0.45)
                path = output / f"{width}-{iteration}-{stage}"
                run_tree = accessibility()
                path.with_suffix(".json").write_text(run_tree)
                if os.getenv("SPOTBEE_STAGE"):
                    expected = {"player": "Fixar no topo", "mini": "Desafixar",
                                "mini-volume": "Desafixar", "restaurado": "Fixar no topo",
                                "biblioteca": "Abrir reprodução na janela", "zoom": "Fechar capa",
                                "retorno": "Músicas", "imersivo": "Alternar tela cheia",
                                "artista": "Discografia", "capas": "Fim de tarde"}
                    if stage in expected:
                        assert expected[stage] in run_tree, stage
                    if stage == "capas" and width != 1280:
                        assert '"Capas"' in run_tree, "A alternância fechou o menu"
                    if stage in ("mini", "restaurado"):
                        geometry = run("xdotool", "getwindowgeometry", "--shell", window)
                        w, h = (340, 406) if stage == "mini" else (width, height)
                        assert f"WIDTH={pixels(w)}" in geometry and f"HEIGHT={pixels(h)}" in geometry, geometry
                if os.getenv("SPOTBEE_PAGES") and stage.startswith("baixo"):
                    last = [16, 32, 48, 57][int(stage[-1]) - 1]
                    assert f"Sintética {last:03}" in run_tree, stage
                if stage == "previa" and os.getenv("SPOTBEE_RULE"):
                    assert "5 faixas" in run_tree, "Prévia divergente"
                if stage == "conflito":
                    assert "preset removido ou modificado" in run_tree
                if stage == "obsoleta":
                    assert "playlist alterada" in run_tree
                size = {"imersivo": (1600, 900), "mini": (340, 406),
                        "mini-volume": (340, 406)}.get(stage, (width, height))
                run("ffmpeg", "-loglevel", "error", "-f", "x11grab", "-video_size", f"{pixels(size[0])}x{pixels(size[1])}",
                    "-i", os.environ["DISPLAY"], "-frames:v", 1, path.with_suffix(".png"))
            if os.getenv("SPOTBEE_VARIANTS"):
                verify_variants(output, width, iteration)
        for key, expected in [("PlaybackStatus", "Paused"), ("Position", "135000000")]:
            assert expected in mpris("org.freedesktop.DBus.Properties.Get", "org.mpris.MediaPlayer2.Player", key)
        mpris("org.mpris.MediaPlayer2.Quit")
        assert app.wait(timeout=10) == 0
        with sqlite3.connect(root / "library.db") as db:
            assert db.execute("SELECT current_id,seek_ms FROM desktop_session").fetchone() == (21, 135000)
            if os.getenv("SPOTBEE_COVER"):
                saved = db.execute("SELECT description,artwork_id FROM playlists WHERE name=?", ("sol",)).fetchone()
                assert saved and saved[0] == "mar" and saved[1] is not None, saved
                print("Playlist, descrição e capa da galeria persistidas", flush=True)
            if os.getenv("SPOTBEE_PAGES"):
                count = db.execute("""SELECT count(*),count(distinct track_id) FROM playlist_tracks
                                      JOIN playlists p ON p.id=playlist_id
                                      WHERE p.name='fixa' AND p.is_smart=0""").fetchone()
                assert count == (57, 57), count
                print("Cópia comum com 57 identidades distintas", flush=True)
            if os.getenv("SPOTBEE_WATCH"):
                enabled = db.execute("""SELECT path FROM library_roots
                                    JOIN watched_roots ON root_id=library_roots.id""").fetchall()
                assert enabled == [(str(root / "Música"),)], enabled
                assert db.execute("SELECT count(*) FROM library_roots").fetchone() == (2,)
                print("Preferência de monitoramento isolada", iteration, flush=True)
            if os.getenv("SPOTBEE_CONFLICT"):
                assert db.execute("SELECT name FROM eq_presets ORDER BY id").fetchall() == [("Fone",), ("externo",)]
                assert db.execute("SELECT name FROM playlists WHERE id=1").fetchone() == ("externa",)
                print("Conflitos de preset e regra detectados, edições da CLI preservadas", flush=True)
            if os.getenv("SPOTBEE_MOSAIC"):
                assert db.execute("SELECT artwork_id FROM playlists WHERE id=2").fetchone()[0] is not None
                print("Cancelar a restauração preservou a capa personalizada", flush=True)
            assert db.execute("SELECT sum(play_count) FROM tracks").fetchone() == (0,)
    finally:
        if app.poll() is None:
            app.terminate()
            app.wait()


def main():
    binaries, output = map(Path, sys.argv[1:])
    output.mkdir()
    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp)
        for key in ("WAYLAND_DISPLAY", "XAUTHORITY", "DISPLAY", "AT_SPI_BUS_ADDRESS"):
            os.environ.pop(key, None)
        for key in ("HOME", "XDG_RUNTIME_DIR", "XDG_CONFIG_HOME", "XDG_CACHE_HOME", "XDG_DATA_HOME"):
            os.environ[key] = tmp
        (root / "null.conf").write_text("pcm.!default { type null }\n")
        os.environ.update(ALSA_CONFIG_PATH=str(root / "null.conf"), LIBGL_ALWAYS_SOFTWARE="1",
                          WINIT_X11_SCALE_FACTOR=str(SCALE), ACCESSKIT_ALWAYS_ON="1")
        seed(root, binaries)
        if os.getenv("SPOTBEE_SCROLL"):
            scroll_catalog(root, binaries, int(os.environ["SPOTBEE_SCROLL"]))
        pair = os.getenv("SPOTBEE_PAIR")
        if os.getenv("SPOTBEE_MOSAIC"):
            with sqlite3.connect(root / "library.db") as db:
                db.execute("DELETE FROM playlist_tracks WHERE playlist_id=2")
                db.execute("""INSERT INTO playlist_tracks(playlist_id,position,track_id,added_at)
                              SELECT 2,row_number() OVER(ORDER BY path)-1,id,1700000000
                              FROM tracks ORDER BY path LIMIT 4""")
        if pair:
            scale_catalog(root)
        reader = None
        xv = sp.Popen(["Xvfb", "-displayfd", "1", "-screen", "0", f"{pixels(1600)}x{pixels(1336)}x24", "-nolisten", "tcp"],
                      stdout=sp.PIPE)
        try:
            os.environ["DISPLAY"] = ":" + xv.stdout.readline().decode().strip()
            run("gdbus", "call", "--session", "--dest", "org.a11y.Bus", "--object-path",
                "/org/a11y/bus", "--method", "org.freedesktop.DBus.Properties.Set",
                "org.a11y.Status", "IsEnabled", "<true>")
            if os.getenv("SPOTBEE_KEYBOARD"):
                reader = silent_orca(output)
                time.sleep(1)
                assert reader.poll() is None
            if pair:
                for iteration in range(6):
                    order = [Path(pair), binaries]
                    for build in order[::1 if iteration % 2 == 0 else -1]:
                        observe(root, build, output, 1280, 800, iteration)
                return
            sizes = [(1280, 800), (900, 640), (480, 480), (768, 1336)]
            if os.getenv("SPOTBEE_EDGES"):
                sizes = [(w, 640) for w in (599, 600, 899, 900, 1079, 1080, 1279, 1280)]
            if any(os.getenv(name) for name in ("SPOTBEE_BATCH", "SPOTBEE_SCROLL",
                                                "SPOTBEE_MOSAIC", "SPOTBEE_CONFLICT", "SPOTBEE_WATCH", "SPOTBEE_RULE", "SPOTBEE_PAGES")):
                sizes = sizes[:1]
            if os.getenv("SPOTBEE_VARIANTS"):
                sizes = sizes[:3]
            if os.getenv("SPOTBEE_COVER"):
                sizes = [(480, 480)]
            isolated = any(os.getenv(name) for name in ("SPOTBEE_SCROLL", "SPOTBEE_COVER",
                                                         "SPOTBEE_CONFLICT", "SPOTBEE_MOSAIC",
                                                         "SPOTBEE_KEYBOARD", "SPOTBEE_VARIANTS"))
            runs = 1 if isolated else int(os.getenv("SPOTBEE_RUNS", "5"))
            for width, height in sizes:
                for iteration in range(runs):
                    observe(root, binaries, output, width, height, iteration)
            if reader:
                assert reader.poll() is None
                report = (output / "orca.log").read_text(errors="replace")
                assert "speech/enable = False" in report
                assert "Locus of focus is [button: 'Personalizar colunas'" in report
        finally:
            try:
                if reader and reader.poll() is None:
                    reader.terminate()
                    reader.wait(timeout=10)
            finally:
                xv.terminate()
                xv.wait()


if __name__ == "__main__":
    if "--private" in sys.argv:
        sys.argv.remove("--private")
        main()
    else:
        os.environ["GSETTINGS_BACKEND"] = "memory"
        with tempfile.TemporaryDirectory() as runtime:
            os.environ.update(XDG_RUNTIME_DIR=runtime, HOME=runtime, XDG_CONFIG_HOME=runtime)
            sp.run(["dbus-run-session", "--", sys.executable, *sys.argv, "--private"], check=True)
