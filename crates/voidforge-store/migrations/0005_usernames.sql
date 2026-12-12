-- Usernames (iteration 2, P6.3; decision log D-073). Each username a person registers, with the
-- dex login it was created for: (issuer, subject) is that login's token identity, the same key as
-- accounts, so the later join can't mismatch. The username is unique ignoring case, which closes
-- the race Decision 4 accepted.
--
-- A row is written before dex is asked to create the login, with the dex user ID chosen up front,
-- so a row is never without its subject. confirmed_at NULL means dex hasn't confirmed the login
-- yet ("pending"): the server deletes a pending row only when dex certainly didn't create it, and
-- resolves an old pending row by asking dex (D-073). No email is kept: dex holds it.
CREATE TABLE usernames (
    issuer       text        NOT NULL CHECK (issuer <> ''),
    subject      text        NOT NULL CHECK (subject <> ''),
    dex_user_id  uuid        NOT NULL CHECK (coalesce(uuid_extract_version(dex_user_id), 0) = 7),
    username     text        NOT NULL
        CHECK (username ~ '^[A-Za-z][A-Za-z0-9_-]{2,19}$' AND lower(username) NOT IN ('you', 'unowned')),
    reserved_at  timestamptz NOT NULL DEFAULT now(),
    confirmed_at timestamptz,
    CONSTRAINT usernames_pkey PRIMARY KEY (issuer, subject),
    CONSTRAINT usernames_dex_user_id_unique UNIQUE (dex_user_id)
);

CREATE UNIQUE INDEX usernames_lower_username_unique ON usernames (lower(username));
