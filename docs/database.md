# Database

PostgreSQL 18. The schema is the one Fast's Alembic creates (`"user"` and `note`), so one database works under any FoxG backend.

SQL files live in `backend/migrations`. The API applies them in name order when it starts, each in its own transaction, and records the name and a checksum in `schema_migrations`. Every statement is `IF NOT EXISTS`, so the API can start against a database Fast already built.

A file that has run is not edited: the database would never get the change. That is **drift**, and it is a file whose checksum differs from the recorded one, or a recorded file that is gone from disk (renumbered, merged, deleted). What a start does about it:

| Situation | Result |
|-----------|--------|
| No drift | new files are applied, nothing else happens |
| Drift, `ENVIRONMENT=local` | a warning naming the files; reset your local database (`dev reset all`) |
| Drift, `DB_RESET_ON_MIGRATION_CHANGE` equals `POSTGRES_DB` | `DROP SCHEMA public CASCADE`, then every file is applied from scratch |
| Drift, `DB_RESET_ON_MIGRATION_CHANGE` names another database | **the API refuses to start**, saying the value names another database |
| Drift, anywhere else | **the API refuses to start**, naming the files: restore them and add the change as a new numbered migration |

So development edits migrations in place (the dev volumes are wiped), and a server that carries an edited file stops
instead of running on a schema that silently disagrees with the code. After a project's first production deploy, treat
the set as frozen and make every change a new numbered file. The decision is one function, `core::db::decide_drift`,
tested without a database (`tests/backend/db_policy.rs`).

### A shared environment whose data is disposable

A company dev or QA host that deploys the branch continuously while migrations are still being edited cannot run in
`local` mode, and a refusal on every schema change means somebody wipes the database by hand. For exactly that host,
`DB_RESET_ON_MIGRATION_CHANGE` is the opt-in. **Its value must be the name of the database it may wipe**, the same
string as `POSTGRES_DB`, so copying the variable to another host cannot take that host's data with it. It is read
**only when drift was found**: a deploy that changes no migration, or only adds one, never wipes anything, however the
variable is set. The check runs under the migration advisory lock, so with two API replicas one rebuilds while the other
waits. The worker does not migrate, so for the seconds of the rebuild it can log failed queries and then recovers.
The first superuser is created again right after (`FIRST_SUPERUSER`). **Never set it on a database whose data matters.**

### The security stamp

`"user".security_stamp` is a random value that is replaced when a user's password changes or the account is
deactivated. Access tokens carry it, and a token whose stamp no longer matches is a `401`. Migration `0001` creates the
column and also adds it with `ADD COLUMN IF NOT EXISTS`, so a database another FoxG kit built gets it too; a row inserted
by a kit that does not know the column gets a random stamp from the column default.

Adminer: http://adminer.localhost, server `db`, port 5432, credentials from `.env`. From the host or an IDE use `localhost:5432`.

After a Postgres volume change: `dev purge infra`, then `dev run infra`.

Production backups and restoring: [deployment.md](deployment.md#backups).
