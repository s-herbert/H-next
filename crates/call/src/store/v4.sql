CREATE TABLE shared_prompt(id INTEGER PRIMARY KEY AUTOINCREMENT) STRICT;
CREATE TABLE prompt_revision(
 id INTEGER PRIMARY KEY AUTOINCREMENT,
 prompt INTEGER NOT NULL REFERENCES shared_prompt(id),
 content TEXT NOT NULL CHECK(json_valid(content))
) STRICT;
CREATE INDEX prompt_history ON prompt_revision(prompt,id DESC);
PRAGMA user_version=4;
