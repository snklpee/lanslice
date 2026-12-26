# Security policy

## Supported versions

Only the newest release gets security fixes. Lanslice is a pre-release, maintained by
one person in their spare time.

## Report a vulnerability

Please don't open a public issue. Use
[private vulnerability reporting](https://github.com/snklpee/lanslice/security/advisories/new)
and include the version, what an attacker can do, and how to reproduce it.

Expect a first answer within a week. You will be kept informed until it is fixed and
credited if you wish.

## Known limits

Anyone who has a link can use it while sharing is on. Use a trusted LAN.
Through alpha.9, browser shares use plaintext HTTP. From alpha.10, each share
uses a fresh self-signed HTTPS certificate. Compare its SHA-256 fingerprint
with the host before proceeding. If your browser cannot show it, use a client
that can verify the certificate or use Quick Share. Never install a permanent
trust exception. Treat the URL and local control output as secrets.
