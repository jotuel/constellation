# Constellation Login Test Harness

A self-contained local Matrix environment for testing **all** of Constellation's login methods against real homeservers (without touching your real Matrix account or desktop keyring).

## What's included

Because Matrix homeservers run either legacy Matrix authentication or delegated OAuth 2.0 / MAS authentication, the harness spins up two local homeservers side-by-side:

| Stack | Homeserver URL | Auth Service | Login methods covered |
|---|---|---|---|
| **synapse-legacy** | `http://localhost:8008` | Built-in | **Password login**, **Account registration**, **Session restore**, **Logout**, **Native Sliding Sync (MSC4186)** |
| **synapse-mas + MAS** | `http://localhost:8009` | `http://localhost:8080` | **OIDC / OAuth 2.0** (RFC 7591 dynamic registration + `fi.joonastuomi.constellation:/callback`), **MSC4108 QR code login** (device auth grant + rendezvous), **Session restore**, **Logout** |

Both servers are seeded with test user `alice` / `password123` (`@alice:legacy.localhost` and `@alice:mas.localhost`).

---

## Quick start

```sh
# 1. Start both servers, run migrations, and seed test accounts
./dev/login-harness/harness.sh up

# 2. Check health & credentials
./dev/login-harness/harness.sh status

# 3. Launch Constellation isolated from your real data & desktop keyring
./dev/login-harness/harness.sh run
```

When finished:

```sh
# Stop containers (keeps database/keys for next run)
./dev/login-harness/harness.sh down

# Or wipe everything (containers, volumes, generated configs, isolated app profile)
./dev/login-harness/harness.sh reset
```

---

## Testing every login method

### 1. Password login
1. Launch `./dev/login-harness/harness.sh run`.
2. Enter:
   - **Homeserver**: `http://localhost:8008`
   - **Username**: `alice`
   - **Password**: `password123`
3. Click **Login**. Constellation authenticates via `/_matrix/client/v3/login` and starts native sliding sync.

### 2. Account registration
1. Click **Need an account?** to switch to registration mode.
2. Enter:
   - **Homeserver**: `http://localhost:8008`
   - **Username**: any new username (e.g. `bob`)
   - **Password**: `password123`
3. Click **Create Account**. Open registration is enabled on `synapse-legacy`.

### 3. OIDC / OAuth 2.0 browser login
> **Desktop URI handler prerequisite:** For the browser redirect back to `fi.joonastuomi.constellation:/callback` to hand off to your running Constellation instance, make sure the `.desktop` scheme handler is registered (`xdg-mime query default x-scheme-handler/fi.joonastuomi.constellation`). If testing an uninstalled debug build, you can also copy the callback URL from the browser and pass it directly as `cargo run -- "fi.joonastuomi.constellation:/callback?code=...&state=..."` while the first instance is running (single-instance IPC forwards it over D-Bus).

1. Enter **Homeserver**: `http://localhost:8009`.
2. Click **Sign in with OIDC**.
3. Constellation performs OAuth metadata discovery and RFC 7591 dynamic client registration against MAS (`http://localhost:8080`), then opens your browser.
4. Sign in with `alice` / `password123` and approve access.
5. The browser redirects to `fi.joonastuomi.constellation:/callback?...`, completing login.

### 4. QR code login (MSC4108)
1. Enter **Homeserver**: `http://localhost:8009`.
2. Click **Sign in with QR Code**.
3. Constellation creates an MSC4108 rendezvous session on `synapse-mas` and renders the QR code.
4. Scan from an existing device logged into `@alice:mas.localhost` (e.g. Element X / another Matrix client supporting MSC4108) and enter the 2-digit check code shown on the existing device into Constellation.

> For fully automated offline testing of the complete MSC4108 cryptographic handshake (including simulated scanning device, E2EE secret bundle transfer, wrong check code, and cancellation), run:
> ```sh
> cargo test --test login_flows
> ```

### 5. Automated live smoke tests
With the containers running (`./dev/login-harness/harness.sh up`), you can run the Rust live-server smoke test suite:

```sh
./dev/login-harness/harness.sh smoke
```

This verifies real HTTP interactions against the running Docker/Podman containers:
- Password login + sliding sync + session restore + logout against `synapse-legacy`
- Fresh account registration against `synapse-legacy`
- OIDC metadata discovery + RFC 7591 dynamic client registration + authorize URL generation against `synapse-mas` + MAS
- MSC4108 rendezvous session creation + valid QR payload generation against `synapse-mas`
- OIDC-not-supported sentinel detection against `synapse-legacy`
