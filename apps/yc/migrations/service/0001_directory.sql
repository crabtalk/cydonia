CREATE TABLE batches (
    slug TEXT PRIMARY KEY,
    name TEXT NOT NULL,
    count INTEGER NOT NULL
);

CREATE TABLE companies (
    slug TEXT PRIMARY KEY,
    name TEXT NOT NULL,
    batch TEXT NOT NULL,
    batch_name TEXT NOT NULL,
    one_liner TEXT NOT NULL,
    website TEXT NOT NULL,
    url TEXT NOT NULL,
    logo TEXT NOT NULL,
    status TEXT NOT NULL,
    team_size INTEGER,
    industry TEXT NOT NULL,
    tags TEXT NOT NULL,
    city TEXT NOT NULL,
    country TEXT NOT NULL,
    year_founded INTEGER,
    partner TEXT NOT NULL
);
CREATE INDEX companies_batch ON companies (batch, name COLLATE NOCASE);

CREATE TABLE founders (
    company TEXT NOT NULL,
    name TEXT NOT NULL,
    title TEXT NOT NULL,
    bio TEXT NOT NULL,
    linkedin TEXT NOT NULL,
    x TEXT NOT NULL,
    avatar TEXT NOT NULL
);
CREATE INDEX founders_company ON founders (company);
