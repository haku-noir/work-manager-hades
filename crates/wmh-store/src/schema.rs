//! 表の定義。
//!
//! 対象、文章、参照は互いに指し合うので、外部キーは確定のときに確かめる。種類で指す先の表が
//! 変わる列（`of_*`、`from_*`、`obj_*`）は、`apply` が確かめる。

/// 足すだけの表。行を消すのも、書き換えるのも断る。`texts` と `requests` は、消去のときだけ、
/// 決まった列を書き換えられる
const APPENDED: [&str; 4] = ["acts", "refs", "events", "proxy_reviews"];

const TABLES: &str = "
CREATE TABLE meta(
  one            INTEGER PRIMARY KEY CHECK (one = 1),
  schema_version INTEGER NOT NULL CHECK (schema_version >= 1),
  generation     TEXT NOT NULL CHECK (length(generation) = 26)
) STRICT;

CREATE TABLE requests(
  op_id  TEXT PRIMARY KEY CHECK (length(op_id) = 26),
  who    BLOB NOT NULL CHECK (length(who) = 32),
  input  BLOB CHECK (length(input) = 32),
  reply  TEXT NOT NULL CHECK (json_valid(reply))
) STRICT;

CREATE TABLE acts(
  op_id      TEXT PRIMARY KEY REFERENCES requests DEFERRABLE INITIALLY DEFERRED,
  by_actor   TEXT NOT NULL REFERENCES actors DEFERRABLE INITIALLY DEFERRED,
  decided_by TEXT NOT NULL REFERENCES actors DEFERRABLE INITIALLY DEFERRED,
  channel    TEXT NOT NULL CHECK (channel IN ('cli', 'screen')),
  source     TEXT REFERENCES refs DEFERRABLE INITIALLY DEFERRED,
  at         INTEGER NOT NULL CHECK (at >= 0)
) STRICT;

CREATE TABLE texts(
  id       TEXT PRIMARY KEY CHECK (length(id) = 26),
  of_kind  TEXT NOT NULL,
  of_id    TEXT NOT NULL,
  field    TEXT NOT NULL,
  body     TEXT NOT NULL,
  ai       TEXT CHECK (ai NOT GLOB '*[^a-z0-9_:,\"{}-]*'),
  external TEXT CHECK (external IN ('none', 'limited', 'public')),
  erasures INTEGER NOT NULL DEFAULT 0 CHECK (erasures >= 0),
  op_id    TEXT NOT NULL REFERENCES acts DEFERRABLE INITIALLY DEFERRED,
  CHECK ((ai IS NULL) = (external IS NULL))
) STRICT;
CREATE INDEX texts_by_of ON texts(of_kind, of_id);

CREATE TABLE refs(
  id         TEXT PRIMARY KEY CHECK (length(id) = 26),
  from_kind  TEXT NOT NULL,
  from_id    TEXT NOT NULL,
  role       TEXT NOT NULL,
  target     TEXT CHECK (target NOT GLOB '*[^a-zA-Z0-9:/@]*'),
  version    INTEGER CHECK (version >= 1),
  unit       TEXT CHECK (unit IN ('turn', 'line', 'page', 't')),
  range_from INTEGER,
  range_to   INTEGER,
  path_text  TEXT REFERENCES texts DEFERRABLE INITIALLY DEFERRED,
  spot_text  TEXT REFERENCES texts DEFERRABLE INITIALLY DEFERRED,
  whole_text TEXT REFERENCES texts DEFERRABLE INITIALLY DEFERRED,
  op_id      TEXT NOT NULL REFERENCES acts DEFERRABLE INITIALLY DEFERRED,
  CHECK ((target IS NULL) = (whole_text IS NOT NULL)),
  CHECK ((unit IS NULL) = (range_from IS NULL) AND (unit IS NULL) = (range_to IS NULL)),
  CHECK (range_from <= range_to)
) STRICT;
CREATE INDEX refs_by_target ON refs(target);
CREATE INDEX refs_by_from ON refs(from_kind, from_id);

CREATE TABLE events(
  seq        INTEGER PRIMARY KEY,
  kind       TEXT NOT NULL,
  obj_kind   TEXT NOT NULL,
  obj_id     TEXT NOT NULL,
  version    INTEGER CHECK (version >= 1),
  field      TEXT,
  from_value TEXT CHECK (from_value NOT GLOB '*[^!-~]*'),
  to_value   TEXT CHECK (to_value NOT GLOB '*[^!-~]*'),
  from_text  TEXT REFERENCES texts DEFERRABLE INITIALLY DEFERRED,
  to_text    TEXT REFERENCES texts DEFERRABLE INITIALLY DEFERRED,
  reason     TEXT REFERENCES texts DEFERRABLE INITIALLY DEFERRED,
  op_id      TEXT NOT NULL REFERENCES acts DEFERRABLE INITIALLY DEFERRED,
  CHECK (from_value IS NULL OR from_text IS NULL),
  CHECK (to_value IS NULL OR to_text IS NULL)
) STRICT;
CREATE INDEX events_by_obj ON events(obj_kind, obj_id);

CREATE TABLE actors(
  id         TEXT PRIMARY KEY CHECK (length(id) = 26),
  kind       TEXT NOT NULL CHECK (kind IN ('person', 'agent', 'automation')),
  name       TEXT NOT NULL REFERENCES texts DEFERRABLE INITIALLY DEFERRED,
  admin      INTEGER NOT NULL CHECK (admin = 0 OR (admin = 1 AND kind = 'person')),
  state      TEXT NOT NULL CHECK (state IN ('active', 'retired')),
  rev        INTEGER NOT NULL CHECK (rev >= 1),
  made_op    TEXT NOT NULL REFERENCES acts DEFERRABLE INITIALLY DEFERRED,
  updated_op TEXT NOT NULL REFERENCES acts DEFERRABLE INITIALLY DEFERRED
) STRICT;

CREATE TABLE projects(
  id         TEXT PRIMARY KEY CHECK (length(id) = 26),
  title      TEXT NOT NULL REFERENCES texts DEFERRABLE INITIALLY DEFERRED,
  summary    TEXT REFERENCES texts DEFERRABLE INITIALLY DEFERRED,
  parent     TEXT CHECK (parent <> id) REFERENCES projects DEFERRABLE INITIALLY DEFERRED,
  state      TEXT NOT NULL CHECK (state IN ('active', 'retired')),
  rev        INTEGER NOT NULL CHECK (rev >= 1),
  ai         TEXT NOT NULL CHECK (ai NOT GLOB '*[^a-z0-9_:,\"{}-]*'),
  external   TEXT NOT NULL CHECK (external IN ('none', 'limited', 'public')),
  made_op    TEXT NOT NULL REFERENCES acts DEFERRABLE INITIALLY DEFERRED,
  updated_op TEXT NOT NULL REFERENCES acts DEFERRABLE INITIALLY DEFERRED
) STRICT;

CREATE TABLE proxy_reviews(
  id         TEXT PRIMARY KEY CHECK (length(id) = 26),
  decision   TEXT NOT NULL,
  obj_kind   TEXT NOT NULL,
  obj_id     TEXT NOT NULL,
  version    INTEGER CHECK (version >= 1),
  record     TEXT CHECK (length(record) = 26),
  own_result INTEGER NOT NULL CHECK (own_result IN (0, 1)),
  op_id      TEXT NOT NULL REFERENCES acts DEFERRABLE INITIALLY DEFERRED
) STRICT;

CREATE TRIGGER texts_fixed BEFORE UPDATE OF id, of_kind, of_id, field, ai, external, op_id ON texts
BEGIN SELECT RAISE(ABORT, '書き換えられない列'); END;
CREATE TRIGGER texts_erased BEFORE UPDATE OF body, erasures ON texts
WHEN NEW.body = OLD.body OR NEW.erasures <> OLD.erasures + 1
BEGIN SELECT RAISE(ABORT, '本文と消去の回数は、一緒に変える'); END;
CREATE TRIGGER requests_fixed BEFORE UPDATE OF op_id, who, reply ON requests
BEGIN SELECT RAISE(ABORT, '書き換えられない列'); END;
CREATE TRIGGER requests_input BEFORE UPDATE OF input ON requests WHEN NEW.input IS NOT NULL
BEGIN SELECT RAISE(ABORT, '消去のほかは書き換えられない'); END;
CREATE TRIGGER actors_fixed BEFORE UPDATE OF id, kind, made_op ON actors
BEGIN SELECT RAISE(ABORT, '書き換えられない列'); END;
CREATE TRIGGER projects_fixed BEFORE UPDATE OF id, made_op ON projects
BEGIN SELECT RAISE(ABORT, '書き換えられない列'); END;
";

/// 全部の表を作るSQL
pub(crate) fn schema() -> String {
    let mut sql = TABLES.to_owned();
    let kept = ["texts", "requests", "actors", "projects"];
    let deletes = APPENDED.iter().chain(&kept).map(|table| ("DELETE", table));
    let updates = APPENDED.iter().map(|table| ("UPDATE", table));
    for (verb, table) in deletes.chain(updates) {
        sql += &format!(
            "CREATE TRIGGER {table}_no_{verb} BEFORE {verb} ON {table}
             BEGIN SELECT RAISE(ABORT, '足すだけの表'); END;\n"
        );
    }
    sql
}
