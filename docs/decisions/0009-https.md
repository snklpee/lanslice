# 0009. HTTPS for local browser shares

On 2026-12-26 the owner requested HTTPS for the LAN server. Keep the
same-network requirement, offline operation and existing token scope.
Generate a certificate in memory per share so no key files can enter a
shared folder. Changing sessions changes both the URL and the fingerprint.

A self-signed certificate avoids external infrastructure. It triggers a
browser warning and needs an independent fingerprint comparison with the
sharing device to authenticate the host. Do not rely on encryption alone to
identify the host. No plaintext listener or permanent trust installation.
Apple app notarization is independent of TLS and remains deferred.
