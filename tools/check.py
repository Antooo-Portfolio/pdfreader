#!/usr/bin/env python3
"""Vérification complète d'un lot : rien n'est sauté, ce qui est indépendant tourne en même temps.

1. types, traductions, remarques de clippy ;
2. tests du moteur et de l'application, chacun dans son propre processus ;
3. construction de l'application (sans setup) ;
4. scénario complet dans l'application, trois fois.

    python tools/check.py                 tout
    python tools/check.py --tests [mot]   seulement les tests (dont le nom contient « mot »)
    python tools/check.py --e2e           seulement le scénario, sur l'exécutable déjà construit
    options : --exe CHEMIN (autre exécutable), --runs N (3), --serial (scénarios l'un après l'autre)
              --stage annotations (une seule étape, à répéter : --runs 24)

Code de sortie : 0 si tout est vert.
"""
import argparse
import json
import os
import shutil
import subprocess
import sys
import tempfile
import time
from concurrent.futures import ThreadPoolExecutor

ROOT = os.path.abspath(os.path.join(os.path.dirname(__file__), ".."))
CORPUS = os.path.join(ROOT, "corpus", "generated")
# Les scénarios écrivent beaucoup (profils du navigateur, copies) : dans le dossier temporaire, sur le disque du système,
# souvent bien plus rapide que celui du projet. Les rapports sont recopiés dans REPORTS.
WORK = os.path.join(tempfile.gettempdir(), "pdfreader-e2e")
REPORTS = os.path.join(ROOT, "target", "e2e")
START = time.time()
# Tests qui comparent des durées à quelques millisecondes : lancés seuls, la machine libre.
ALONE = {"engine_host_round_trip_crash_and_garbage"}


def say(text):
    print(f"[{time.time() - START:4.0f} s] {text}", flush=True)


# Construction incrémentale de l'application pour les vérifications seulement : les versions publiées
# (tools/release/build.py lancé seul) gardent leurs réglages, et sont essayées une fois installées.
FAST = {**os.environ, "CARGO_PROFILE_RELEASE_INCREMENTAL": "true"}


def run(label, cmd, **kw):
    """Lance une commande ; n'affiche sa sortie que si elle échoue."""
    t = time.time()
    p = subprocess.run(cmd, cwd=kw.pop("cwd", ROOT), stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True, encoding="utf-8", errors="replace", **kw)
    say(f"{'ok ' if p.returncode == 0 else 'KO '} {label} ({time.time() - t:.0f} s)")
    if p.returncode:
        print(p.stdout[-6000:], flush=True)
    return p.returncode == 0


def clippy():
    """Remarques de clippy sur les fichiers modifiés depuis la branche principale publiée ; les
    erreurs comptent partout."""
    def git(*a):
        return subprocess.run(["git", *a], cwd=ROOT, capture_output=True, text=True, encoding="utf-8", check=True).stdout.splitlines()

    base = git("merge-base", "HEAD", "origin/main")[0]
    changed = set(git("diff", "--name-only", base) + git("ls-files", "--others", "--exclude-standard"))
    t = time.time()
    p = subprocess.run(["cargo", "clippy", "-p", "pdfreader-engine", "-p", "pdfreader-desktop", "--all-targets", "--message-format=json"], cwd=ROOT, capture_output=True, text=True, encoding="utf-8", errors="replace")
    found, old = {}, set()
    for line in p.stdout.splitlines():
        m = json.loads(line) if line.startswith("{") else {}
        if m.get("reason") != "compiler-message":
            continue
        m = m["message"]
        files = {s["file_name"].replace("\\", "/") for s in m["spans"]}
        if m["level"] == "error" or files & changed:
            found[m["rendered"]] = 1
        elif files:
            old.add(m["rendered"])
    ok = p.returncode == 0 and not found
    say(f"{'ok ' if ok else 'KO '} clippy : {len(found)} remarques sur les fichiers modifiés, {len(old)} ailleurs ({time.time() - t:.0f} s)")
    for text in found:
        print(text, flush=True)
    if p.returncode and not found:
        print(p.stderr[-3000:], flush=True)
    return ok


def test_programs():
    """Construit les tests ; renvoie (programme, dossier de travail)."""
    cmd = ["cargo", "test", "--no-run", "-p", "pdfreader-engine", "-p", "pdfreader-desktop", "--message-format=json"]
    t = time.time()
    p = subprocess.run(cmd, cwd=ROOT, capture_output=True, text=True, encoding="utf-8", errors="replace")
    say(f"{'ok ' if p.returncode == 0 else 'KO '} tests construits ({time.time() - t:.0f} s)")
    out = []
    for line in p.stdout.splitlines():
        m = json.loads(line) if line.startswith("{") else {}
        if m.get("reason") == "compiler-message" and m["message"]["level"] == "error":
            print(m["message"]["rendered"], flush=True)
        if m.get("reason") == "compiler-artifact" and m.get("executable") and m["profile"]["test"]:
            out.append((m["executable"], os.path.dirname(m["manifest_path"])))
    if p.returncode:
        print(p.stderr[-3000:], flush=True)
        return None
    return out


def tests(programs, alone, word=""):
    """Lance les tests ordinaires, ou (`alone`) ceux qui mesurent des durées, l'un après l'autre."""
    if programs is None:
        return False
    todo = []
    for exe, cwd in programs:
        listed = subprocess.run([exe, "--list", "--format", "terse"], cwd=cwd, capture_output=True, text=True, encoding="utf-8").stdout
        todo += [(exe, cwd, l[: -len(": test")]) for l in listed.splitlines() if l.endswith(": test") and word in l and (l[: -len(": test")] in ALONE) == alone]

    def one(t):
        exe, cwd, name = t
        p = subprocess.run([exe, name, "--exact"], cwd=cwd, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True, encoding="utf-8", errors="replace")
        # Un test qui n'aurait pas tourné ne compte pas comme réussi.
        state = "ignoré" if " 1 ignored" in p.stdout else "ok" if p.returncode == 0 and " 1 passed" in p.stdout else "KO"
        return name, state, p.stdout

    t = time.time()
    # La moitié des cœurs : les tests eux-mêmes en utilisent plusieurs, et le PC reste utilisable.
    with ThreadPoolExecutor(1 if alone else max(2, (os.cpu_count() or 4) // 2)) as pool:
        results = list(pool.map(one, todo))
    bad = [r for r in results if r[1] == "KO"]
    skipped = [r[0] for r in results if r[1] == "ignoré"]
    if not results and word:
        return None
    say(f"{'KO ' if bad or not results else 'ok '} {'tests de durée, seuls : ' if alone else ''}{len(results) - len(bad) - len(skipped)} tests réussis, {len(bad)} en échec, {len(skipped)} ignorés {skipped or ''} ({time.time() - t:.0f} s)")
    for name, _, out in bad:
        print(f"--- {name}\n{out[-3000:]}", flush=True)
    return bool(results) and not bad


# Couleurs imposées par le navigateur, comme en contraste élevé de Windows, pour cette application seulement.
CONTRAST = {}


def scenario(n, exe, stage=""):
    """Un passage du scénario, dans son dossier, avec ses données et son profil WebView2."""
    d = os.path.join(WORK, f"{'contraste' if CONTRAST else 'passage'}-{n}")
    # Juste après un autre passage, WebView2 peut tenir encore quelques fichiers.
    for _ in range(40):
        shutil.rmtree(d, ignore_errors=True)
        if not os.path.exists(d):
            break
        time.sleep(0.5)
    os.makedirs(d)
    for f in os.listdir(CORPUS):
        if f.endswith(".pdf") and not f.startswith("11-gros"):
            shutil.copy(os.path.join(CORPUS, f), d)
    for src, dst in (("01-texte-10p.pdf", "ext-a.pdf"), ("08-formulaire-acroform.pdf", "ext-b.pdf"), ("08-formulaire-acroform.pdf", "a-corriger.pdf"), ("01-texte-10p.pdf", "13-internet.pdf"), ("12-pieces-jointes.pdf", "a-alleger.pdf"), ("01-texte-10p.pdf", "a-joindre.pdf"), ("01-texte-10p.pdf", "a-numeroter.pdf"), ("16-contrat-v1.pdf", "serie-1.pdf"), ("17-contrat-v2.pdf", "serie-2.pdf"), ("01-texte-10p.pdf", "a-commenter.pdf")):
        shutil.copy(os.path.join(CORPUS, src), os.path.join(d, dst))
    for f in ("calques-masques.pdf", "balise.pdf", "paragraphes.pdf", "suite.pdf", "tableaux.pdf", "scans.pdf", "plan.pdf"):
        shutil.copy(os.path.join(ROOT, "crates", "engine", "tests", "data", f), d)
    # Signatures d'un autre logiciel : une exacte, une au contenu changé après coup.
    signed = open(os.path.join(ROOT, "crates", "engine", "tests", "data", "signed", "ec-horodate.pdf"), "rb").read()
    for name, data in (("signe-autorite", signed), ("signe-falsifie", signed.replace(b"(Contrat signe)", b"(Contrat FAUX!)", 1))):
        with open(os.path.join(d, name + ".pdf"), "wb") as f:
            f.write(data)
    os.makedirs(os.path.join(d, "numerotes"))
    # Dossier à fouiller : un sous-dossier, et des fichiers où l'on ne peut rien chercher.
    f = os.path.join(d, "dossier")
    os.makedirs(os.path.join(f, "archives"))
    for src, dst in (("01-texte-10p.pdf", "rapport.pdf"), ("16-contrat-v1.pdf", "archives/contrat.pdf"), ("09-chiffre-aes256.pdf", "protege.pdf"), ("06-scan-sans-texte.pdf", "scan.pdf"), ("01-texte-10p.pdf", "arrete-le-moteur.pdf"), ("02-texte-1000p.pdf", "volume.pdf")):
        shutil.copy(os.path.join(CORPUS, src), os.path.join(f, dst))
    for name in ("abime.pdf", "notes.txt"):
        with open(os.path.join(f, name), "w") as out:
            out.write("contrat")
    # Fichier marqué « vient d'Internet ».
    with open(os.path.join(d, "13-internet.pdf") + ":Zone.Identifier", "w") as f:
        f.write("[ZoneTransfer]\nZoneId=3\n")
    report = os.path.join(d, "report.json")
    env = {**os.environ, "PDFREADER_E2E": report, "PDFREADER_E2E_WATCHDOG_MS": "3000", "WEBVIEW2_USER_DATA_FOLDER": os.path.join(d, "webview"), "PDFREADER_E2E_STAGE": stage, **CONTRAST}
    t = time.time()
    p = subprocess.Popen([exe, os.path.join(d, "01-texte-10p.pdf")], env=env, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    try:
        p.wait(400)
    except subprocess.TimeoutExpired:
        p.kill()
        return n, 0, ["pas de réponse après 400 s"], time.time() - t
    if not os.path.exists(report):
        return n, 0, [f"pas de rapport (code {p.returncode})"], time.time() - t
    kept = os.path.join(REPORTS, os.path.basename(d))
    os.makedirs(kept, exist_ok=True)
    shutil.copy(report, kept)
    r = json.load(open(report, encoding="utf-8"))
    parts = {k: v for k, v in r.items() if isinstance(v, dict) and "ok" in v}
    bad = [f"{k} : {json.dumps(v, ensure_ascii=False)[:1500]}" for k, v in parts.items() if not v["ok"]]
    # Réponse, réaction et statuts reliés à leur commentaire dans le fichier même, pour les autres lecteurs.
    sent = os.path.join(d, "a-commenter-renvoye.pdf")
    if os.path.exists(sent):
        data = open(sent, "rb").read()
        if data.count(b"/IRT ") < 4 or data.count(b"/StateModel") < 2:
            bad.append("réactions : réponses ou statuts non reliés dans le fichier enregistré")
    if not r.get("ok") and not bad:
        bad = [str(r.get("error") or "résultat global faux")]
    return n, len(parts), bad, time.time() - t


def e2e(exe, runs, serial, stage=""):
    t = time.time()
    with ThreadPoolExecutor(1 if serial else min(runs, 3)) as pool:
        results = list(pool.map(lambda n: scenario(n, exe, stage), range(1, runs + 1)))
    for n, parts, bad, took in results:
        say(f"{'KO ' if bad else 'ok '} scénario {n} : {parts} parties ({took:.0f} s)")
        for b in bad:
            print("    " + b, flush=True)
    # Une partie absente d'un passage est un échec, pas un succès.
    same = len({r[1] for r in results}) == 1
    if not same:
        say("KO  les passages n'ont pas joué le même nombre de parties")
    say(f"scénarios terminés ({time.time() - t:.0f} s)")
    return same and not any(r[2] for r in results)


def main():
    if hasattr(sys.stdout, "reconfigure"):
        sys.stdout.reconfigure(encoding="utf-8")
    a = argparse.ArgumentParser()
    a.add_argument("--tests", nargs="?", const="", default=None)
    a.add_argument("--e2e", action="store_true")
    a.add_argument("--exe", default=os.path.join(ROOT, "target", "release", "PDFReader.exe"))
    a.add_argument("--runs", type=int, default=3)
    a.add_argument("--serial", action="store_true")
    a.add_argument("--contraste", action="store_true", help="scénario en contraste élevé (couleurs imposées à la page seulement, sans toucher aux réglages de Windows)")
    a.add_argument("--stage", default="", help="une seule étape du scénario, à répéter (« annotations », « filigrane », « lecture », « paragraphe », « champs », « articles », « certificat », « word », « excel », « powerpoint », « rogner », « numeros », « impression », « tampons », « creer », « dossier », « scan », « calques », « certifier », « numeriser », « defilement », « office », « web », « store », « imprimante », « orthographe », « optimiser », « joindre », « bates », « reactions »)")
    a = a.parse_args()
    if a.contraste:
        CONTRAST["WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS"] = "--force-high-contrast"
    if a.tests is not None:
        programs = test_programs()
        done = [tests(programs, False, a.tests), tests(programs, True, a.tests)]
        if done == [None, None]:
            say(f"KO  aucun test dont le nom contient « {a.tests} »")
        ok = any(done) and False not in done
    elif a.e2e:
        ok = e2e(a.exe, a.runs, a.serial, a.stage)
    else:
        npm = shutil.which("npm") or "npm"
        with ThreadPoolExecutor(3) as pool:
            web = [pool.submit(run, "types", [npm, "run", "-s", "typecheck"]), pool.submit(run, "traductions", [npm, "run", "-s", "i18n:check"])]
            # L'application se construit dans un autre dossier (release) que clippy et les tests.
            app = pool.submit(run, "application construite", [sys.executable, os.path.join(ROOT, "tools", "release", "build.py"), "--no-bundle"], env=FAST)
            ok = clippy()
            programs = test_programs()
            ok = all([ok, tests(programs, False), app.result(), *[f.result() for f in web]])
        ok = tests(programs, True) and ok
        # Le scénario seul, une fois la machine libre : ses délais ne doivent rien à la compilation.
        ok = ok and e2e(a.exe, a.runs, a.serial)
    say("tout est vert" if ok else "ÉCHEC")
    sys.exit(0 if ok else 1)


main()
