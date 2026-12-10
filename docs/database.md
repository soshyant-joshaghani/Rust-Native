# Database

PostgreSQL 18. The schema is the one Fast's Alembic creates (`"user"` and `note`), so one database works under any FoxG backend.

SQL files live in `backend/migrations`. The API applies them in name order when it starts, each in its own transaction, and records the name and a checksum in `schema_migrations`. Every statement is `IF NOT EXISTS`, so the API can start against a database Fast already built.

A file that has run is not edited: the database would never get the change, so outside `ENVIRONMENT=local` the API refuses to start (locally it warns). Add a new file instead. Before a project's first deploy, edit freely and reset the local database.

Adminer: http://adminer.localhost, server `db`, port 5432, credentials from `.env`. From the host or an IDE use `localhost:5432`.

After a Postgres volume change: `dev purge infra`, then `dev run infra`.

Production backups and restoring: [deployment.md](deployment.md#backups).
