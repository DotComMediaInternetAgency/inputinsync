# Security

## Reporting a problem

Report vulnerabilities privately through **Security → Report a vulnerability** on the
GitHub repository, not in a public issue.

## What InputInSync protects

- Pairing needs approval on the other computer. Later connections are authenticated with a
  per-pair key (HMAC challenge and response).
- A share-only pairing can send tabs and text but never control, mirror or read the clipboard.
- An Android phone is approved once and keeps its own key, encrypted by the Android Keystore.
  It has full control until removed under **Settings → Phone**. Its key cannot act as a paired
  computer.
- The phone controller needs the token in the QR code or link. Treat the link like a password
  and rotate it if it was shared by mistake.
- Updates are installed only when signed with the project's update key.

## What it does not protect

- Traffic between devices and to the phone controller is **not encrypted**. Anyone who can
  watch your network can read it, including typed text and clipboard contents. Use a trusted
  network or Tailscale.
- The installers are not signed by Apple or Microsoft.
- Do not expose ports 7444-7446 to the internet.
