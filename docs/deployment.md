# Deployment

```bat
__ctrl__\rust-native-ctrl.bat prod start
__ctrl__\rust-native-ctrl.bat prod stop
```

`prod start` builds `compose.yml`: backend, worker, the installed web client (`frontend/web`, copied from Rust-Svelte), Postgres, Redis, Traefik and the nightly database backup. The API applies migrations on start, so there is no separate prestart step.

Set these in `.env` before the first start:

| Variable | Value |
|----------|-------|
| `DOMAIN` | The domain your DNS points at. Every URL and CORS origin follows it. |
| `ACME_EMAIL` | Where Let's Encrypt writes if a certificate cannot be renewed. |
| `SECRET_KEY` | At least 32 random characters: `python -c "import secrets; print(secrets.token_urlsafe(32))"` |
| `FIRST_SUPERUSER_PASSWORD`, `POSTGRES_PASSWORD` | Your own. The API refuses to start with an example one. |

Remote commands use `__ctrl__/servers.json` and the example files under `__ctrl__/safe/`. Real keys stay gitignored.

## What is public

Ports 80 and 443, nothing else.

**Client address.** The API trusts `X-Forwarded-For` only from the right and only `TRUSTED_PROXY_HOPS` entries deep (default `1` in `compose.yml`: Traefik). Set `2` when a CDN sits in front of Traefik. Too high lets a caller choose their own address and so dodge the per-address sign-in limit; too low makes every caller look like the proxy. Test it: sign in with a wrong password from two machines and check the log lines carry two addresses. There is no Traefik dashboard, and `/docs`, `/sdoc` and the OpenAPI document answer 404 unless `EXPOSE_API_DOCS=true`.

## Database console

Adminer runs only when you start it, and listens only on the VM itself.

On the VM:

```bash
docker compose --profile admin up -d adminer
```

On your machine, then open http://localhost:8081 and log in with server `db` and the `POSTGRES_*` values:

```bash
ssh -L 8081:127.0.0.1:8081 <user>@<VM IP>
```

On the VM, when you are done:

```bash
docker compose --profile admin rm -sf adminer
```

## Backups

`db-backup` writes `backups/<database>-<UTC time>.dump` when it starts and once a day, and deletes dumps older than `BACKUP_KEEP_DAYS` (14). **A dump that stays on the VM is not a backup**, so copy them somewhere else:

```bash
scp "<user>@<VM IP>:projects/rust-native/backups/*.dump" .
```

To restore, on the VM. This replaces the current data:

```bash
docker compose stop backend worker
docker compose exec -T db sh -c 'pg_restore --clean --if-exists --no-owner -U "$POSTGRES_USER" -d "$POSTGRES_DB"' < backups/<file>.dump
docker compose start backend worker
```
