-- Initial user table. Same shape as Fast's Alembic revision 001, plus security_stamp.
CREATE TABLE IF NOT EXISTS "user" (
    id uuid PRIMARY KEY,
    email varchar(255) NOT NULL,
    is_active boolean NOT NULL,
    is_superuser boolean NOT NULL,
    full_name varchar(255),
    hashed_password varchar NOT NULL,
    -- Replaced when the password changes or the account is deactivated; access tokens carry it.
    security_stamp varchar(64) NOT NULL DEFAULT gen_random_uuid()::text
);

-- For a table another FoxG kit (or Fast's Alembic) created without the column.
ALTER TABLE "user" ADD COLUMN IF NOT EXISTS security_stamp varchar(64) NOT NULL DEFAULT gen_random_uuid()::text;

CREATE UNIQUE INDEX IF NOT EXISTS ix_user_email ON "user" (email);
