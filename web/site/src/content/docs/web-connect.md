---
title: Web Connect
description: Pair a phone browser with the desktop app and continue your sessions.
---

Web Connect is a browser preview for Agentaps desktop sessions. Its static site serves the landing page at `/` and the browser UI at `/connect/`. The browser connects directly to the running desktop app through Iroh. Agent processes and project files stay on the desktop computer or SSH host.

## Pair a browser

1. Open Agentaps on the desktop and select the phone icon at the bottom of the sidebar. A QR code and linked browsers appear in the main window.
2. On your phone, open [Web Connect](https://agentaps.dev/connect/) and allow camera access to scan the QR code. You can also open the pairing link directly. The site in the QR code must match the site open on your phone.
3. Choose **Pair with phone unlock** or **Pair with passphrase**. Phone unlock requires a compatible browser and passkey with WebAuthn PRF support; the system may verify you with a fingerprint, face scan, or device PIN. Otherwise, use a unique passphrase of at least 15 characters.

If Remote Control shows two different sites, compare the address on your phone with the one above the QR code. The scheme, hostname and port must match. To return to `agentaps.dev`, clear **Web Connect address** in desktop **Settings > Advanced** and scan the updated code at [Remote Control](https://agentaps.dev/connect/). If you start Agentaps with `AGENTAPS_WEB_URL`, that value overrides the setting.

The pairing link contains a one time enrollment secret. Keep unused links private. When you open a link, the page removes the secret from the address bar; scanning within the page keeps it out of the address bar altogether. The page exchanges the secret for an access token and stores that token and the desktop's public Iroh ID as an AES-GCM encrypted browser record. The pairing link then expires. Pair on the final HTTPS site because browser storage and passkeys belong to that site's origin.

The desktop stores its Iroh identity and linked browser credentials in your user-global SecretSpec provider. Configure a default with `secretspec config global init`. If the default is missing or fails, Agentaps shows the path it checked and lets you select a provider for this run. Choices include a system keyring, 1Password, or another SecretSpec provider name or URI. This choice does not change the default. Select the same provider next time to preserve existing pairings. Text based providers can store the UTF-8 JSON value.

## Reconnect and manage access

Return to [Web Connect](https://agentaps.dev/connect/) to see desktops saved in this browser. You can rename a saved desktop, unlock it with your chosen method, or pair another one. Select **Lock** on the Sessions screen to return to saved desktops. The page also locks when hidden or reloaded. If browser storage is cleared, the passkey becomes unavailable, or you forget the passphrase, pair again from the desktop. To change protection methods, open a new pairing link and choose the other method.

Select **Unpair** beside a saved desktop and confirm with phone unlock or your passphrase. Once the desktop revokes this browser's access, Remote Control removes the saved connection. Other browsers stay paired. If the desktop is offline, runs an older version, or you cannot unlock, choose **Remove from this browser only**. This leaves access enabled on the desktop until you revoke it there.

The desktop pairing view lists linked browsers. Revoke a browser there to prevent new requests from it. Older shared-token pairings appear as **Previously paired browsers** and can only be revoked together. A revoked browser may still show cached conversation content until it refreshes. Pair it again with a fresh QR code if needed.

The unlock method protects the saved token if someone gets your phone. It does not protect an already open browser session or a phone whose passphrase or device PIN is known to the person holding it. Closing Agentaps ends browser access until the app runs again. To rotate the Iroh identity and revoke every browser and pairing link, close Agentaps and remove the `MOBILE_CREDENTIALS` entry for project `agentaps` and profile `default` from the provider you used, then start Agentaps again.

## Browser capabilities and limits

After unlocking, Web Connect shows the desktop's projects and sessions. Use **Current**, **Active**, or **Archived** to browse, or search across all three by project, branch, agent, or session title. Select a session to open its conversation. Selecting an archived session reopens it on the desktop. Use **Sessions** in the conversation header to return to the list with your search and filter still in place. Use an up-to-date desktop build to see session titles and archived sessions.

The browser can start a local or SSH session, send prompts, stop turns, and answer ACP permission requests. **Other project** accepts a local absolute path or `ssh://host/absolute/path`; **Custom ACP command** accepts an executable and arguments. It shows the latest 100 messages per session and shortens long messages. Diff review and ACP form questions are not yet available in the browser.

Both devices need network access to a compatible Iroh relay. The browser uses WebGPU when available and falls back to WebGL2 if WebGPU cannot initialize.
