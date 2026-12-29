#!/usr/bin/env python3
"""Fait le paquet MSIX à déposer dans l'Espace partenaires de Microsoft (Microsoft Store).

L'application est celle déjà construite (`python tools/release/build.py`), sans rien recompiler : dans un paquet du Store, elle
laisse le Store faire ses mises à jour. Le paquet n'est pas signé : le Store le signe lui-même après examen.

Les trois premières valeurs de store/identite.json viennent de l'Espace partenaires (Gestion du produit → Identité du produit) :
« nom » (Package/Identity/Name), « editeur » (Package/Identity/Publisher, « CN=… »), « editeurAffiche ». Tant qu'elles sont vides,
le paquet produit est un paquet d'essai, que le Store refuserait.

    python tools/release/store.py [--exe chemin]   →  target/store/PDFReader_<version>_x64.msix
"""
import argparse
import glob
import json
import os
import re
import shutil
import subprocess
import sys
from xml.sax.saxutils import escape, quoteattr

ROOT = os.path.abspath(os.path.join(os.path.dirname(__file__), "..", ".."))
TAURI = os.path.join(ROOT, "apps", "desktop", "src-tauri")
OUT = os.path.join(ROOT, "target", "store")

MANIFEST = """<?xml version="1.0" encoding="utf-8"?>
<Package xmlns="http://schemas.microsoft.com/appx/manifest/foundation/windows10"
  xmlns:uap="http://schemas.microsoft.com/appx/manifest/uap/windows10"
  xmlns:uap3="http://schemas.microsoft.com/appx/manifest/uap/windows10/3"
  xmlns:rescap="http://schemas.microsoft.com/appx/manifest/foundation/windows10/restrictedcapabilities"
  IgnorableNamespaces="uap uap3 rescap">
  <Identity Name={name} Publisher={publisher} Version={version} ProcessorArchitecture="x64" />
  <Properties>
    <DisplayName>{title}</DisplayName>
    <PublisherDisplayName>{shown}</PublisherDisplayName>
    <Logo>images\\StoreLogo.png</Logo>
  </Properties>
  <Dependencies>
    <TargetDeviceFamily Name="Windows.Desktop" MinVersion="10.0.19041.0" MaxVersionTested="10.0.26100.0" />
  </Dependencies>
  <Resources>
    <Resource Language="fr-FR" />
    <Resource Language="en-US" />
  </Resources>
  <Applications>
    <Application Id="PDFReader" Executable="PDFReader.exe" EntryPoint="Windows.FullTrustApplication">
      <uap:VisualElements DisplayName={title_attr} Description="Lire, annoter, remplir et signer des PDF." BackgroundColor="transparent"
        Square150x150Logo="images\\Square150x150Logo.png" Square44x44Logo="images\\Square44x44Logo.png">
        <uap:DefaultTile Wide310x150Logo="images\\Wide310x150Logo.png" />
      </uap:VisualElements>
      <Extensions>
        <uap3:Extension Category="windows.fileTypeAssociation">
          <uap3:FileTypeAssociation Name="pdf" Parameters="&quot;%1&quot;">
            <uap:SupportedFileTypes>
              <uap:FileType ContentType="application/pdf">.pdf</uap:FileType>
            </uap:SupportedFileTypes>
          </uap3:FileTypeAssociation>
        </uap3:Extension>
      </Extensions>
    </Application>
  </Applications>
  <Capabilities>
    <Capability Name="internetClient" />
    <rescap:Capability Name="runFullTrust" />
  </Capabilities>
</Package>
"""


def kit(tool):
    """Outil du kit de développement Windows, version la plus récente."""
    found = glob.glob(os.path.join(os.environ.get("ProgramFiles(x86)", r"C:\Program Files (x86)"), "Windows Kits", "10", "bin", "10.*", "x64", tool))
    if not found:
        sys.exit(f"{tool} introuvable : il faut le kit de développement Windows (SDK).")
    return max(found, key=lambda p: [int(n) for n in re.findall(r"\d+", p.split(os.sep)[-3])])


def store_version(version):
    """Le Store refuse une version qui commence par 0 et réserve le quatrième nombre : 0.26.0 devient 1.26.0.0, 1.0.0 devient 2.0.0.0."""
    major, minor, patch = (int(n) for n in version.split("."))
    return f"{major + 1}.{minor}.{patch}.0"


def run(*cmd, cwd=None):
    p = subprocess.run(cmd, cwd=cwd, capture_output=True, text=True, errors="replace")
    if p.returncode:
        sys.exit(f"{os.path.basename(cmd[0])} : {(p.stdout + p.stderr)[-2500:]}")


def main():
    sys.stdout.reconfigure(encoding="utf-8")
    a = argparse.ArgumentParser()
    a.add_argument("--exe", default=os.path.join(ROOT, "target", "release", "PDFReader.exe"))
    a = a.parse_args()
    conf = json.load(open(os.path.join(TAURI, "tauri.conf.json"), encoding="utf-8"))
    identity = json.load(open(os.path.join(ROOT, "store", "identite.json"), encoding="utf-8"))
    trial = not all(identity[k].strip() for k in ("nom", "editeur", "editeurAffiche"))
    name, publisher, shown = ("PDFReader.Essai", "CN=Essai", "Essai") if trial else (identity["nom"], identity["editeur"], identity["editeurAffiche"])
    if not publisher.startswith("CN="):
        sys.exit("« editeur » doit commencer par « CN= » : recopiez Package/Identity/Publisher.")

    layout = os.path.join(OUT, "contenu")
    shutil.rmtree(layout, ignore_errors=True)
    os.makedirs(layout)
    shutil.copy(a.exe, os.path.join(layout, "PDFReader.exe"))
    for src, dst in conf["bundle"]["resources"].items():
        shutil.copy(os.path.join(TAURI, src), os.path.join(layout, dst))
    shutil.copytree(os.path.join(ROOT, "store", "images"), os.path.join(layout, "images"))
    title = identity["titre"]
    with open(os.path.join(layout, "AppxManifest.xml"), "w", encoding="utf-8") as f:
        f.write(MANIFEST.format(name=quoteattr(name), publisher=quoteattr(publisher), version=quoteattr(store_version(conf["version"])), title=escape(title), title_attr=quoteattr(title), shown=escape(shown)))

    # Index des images, pour que Windows choisisse la bonne taille.
    pri = os.path.join(OUT, "priconfig.xml")
    run(kit("makepri.exe"), "createconfig", "/cf", pri, "/dq", "fr-FR", "/o")
    # Tout dans un seul index : le découpage par langue et par taille ne vaut que pour un lot de paquets.
    with open(pri, encoding="utf-8") as f:
        config = f.read()
    with open(pri, "w", encoding="utf-8") as f:
        f.write(re.sub(r"<packaging>.*?</packaging>", "", config, flags=re.S))
    run(kit("makepri.exe"), "new", "/pr", layout, "/cf", pri, "/of", os.path.join(layout, "resources.pri"), "/mn", os.path.join(layout, "AppxManifest.xml"), "/o")
    target = os.path.join(OUT, f"PDFReader_{conf['version']}_x64{'_essai' if trial else ''}.msix")
    run(kit("makeappx.exe"), "pack", "/d", layout, "/p", target, "/o")
    print(f"{os.path.relpath(target, ROOT)} ({os.path.getsize(target) / 1e6:.1f} Mo){' : paquet d’essai, store/identite.json est vide' if trial else ''}")


if __name__ == "__main__":
    main()
