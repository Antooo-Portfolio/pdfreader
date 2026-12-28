# Notes pour l'examen (à coller en anglais)

**Why runFullTrust is needed**

PDFReader is a desktop (Win32) PDF reader and editor. It needs full trust to open and save PDF files at any location the user chooses, to
print to installed printers, to use scanners, to sign with the certificates in the user's Windows certificate store, and to run its
PDF engine in a separate process so that a malformed file cannot take the application down.

**How to test**

Open any PDF from the home screen (« Ouvrir un fichier » / "Open a file"). No account is needed and there is no paid feature. The interface
follows the Windows display language (French or English).

The application only connects to the Internet when the user asks for it: to timestamp a digital signature, or to create a PDF from a web page.
