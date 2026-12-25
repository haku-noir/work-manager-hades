//! 表の定義。
//!
//! 対象、文章、参照は互いに指し合うので、外部キーは確定のときに確かめる。種類で指す先の表が
//! 変わる列（`of_*`、`from_*`、`obj_*`）は、`apply` が確かめる。

/// 足すだけの表。行を消すのも、書き換えるのも断る。`texts` と `requests` は、消去のときだけ、
/// 決まった列を書き換えられる
const APPENDED: [&str; 24] = [
    "acts",
    "events",
    "entrustments",
    "criteria",
    "goal_requirements",
    "document_versions",
    "assignments",
    "conditions",
    "run_artifacts",
    "report_checks",
    "artifact_versions",
    "artifact_made_from",
    "integrations",
    "assessments",
    "assessment_evidence",
    "assessment_children",
    "question_groups",
    "question_versions",
    "question_options",
    "question_targets",
    "answers",
    "answer_evidence",
    "conclusions",
    "conclusion_evidence",
];
/// 対象の表。行は消せず、IDと、作った操作は書き換えられない
pub(crate) const OBJECTS: [&str; 9] = [
    "actors",
    "projects",
    "goals",
    "tasks",
    "documents",
    "runs",
    "reports",
    "artifacts",
    "questions",
];
/// 終わりの欄（`ended_op` と、その理由や結果）だけを、空いているときに一度だけ埋められる表
const ENDED: [&str; 7] = [
    "refs",
    "grants",
    "own_result_permits",
    "task_waits",
    "acceptances",
    "achievements",
    "proxy_reviews",
];
/// 今の結び付きの表。外すと行を消す。前の結び付きは `events` に残る
const LINKS: [&str; 4] = [
    "project_links",
    "task_goals",
    "task_dependencies",
    "question_links",
];
/// 定義の表。版のない1行（版を0と書く）だけを、消して書き直せる
const DEFINITIONS: [&str; 5] = [
    "goal_versions",
    "goal_version_criteria",
    "task_versions",
    "acceptance_conditions",
    "task_inputs",
];
/// 並びの表と、その持ち主の行の条件。並びを先に書き、持ち主を最後に書く。持ち主ができた後は、
/// 並びに足せない（WMH-13）
const LISTS: [(&str, &str); 13] = [
    (
        "goal_version_criteria",
        "goal_versions WHERE goal = NEW.goal AND version = NEW.version AND version > 0",
    ),
    (
        "acceptance_conditions",
        "task_versions WHERE task = NEW.task AND version = NEW.version AND version > 0",
    ),
    (
        "task_inputs",
        "task_versions WHERE task = NEW.task AND version = NEW.version AND version > 0",
    ),
    (
        "goal_requirements",
        "criteria WHERE id = NEW.criterion AND revision = NEW.revision",
    ),
    ("run_artifacts", "reports WHERE id = NEW.report"),
    ("report_checks", "reports WHERE id = NEW.report"),
    (
        "assessment_evidence",
        "assessments WHERE id = NEW.assessment",
    ),
    (
        "assessment_children",
        "assessments WHERE id = NEW.assessment",
    ),
    (
        "question_options",
        "question_versions WHERE question = NEW.question AND version = NEW.version",
    ),
    (
        "question_targets",
        "question_versions WHERE question = NEW.question AND version = NEW.version",
    ),
    ("answer_evidence", "answers WHERE id = NEW.answer"),
    (
        "conclusion_evidence",
        "conclusions WHERE id = NEW.conclusion",
    ),
    (
        "artifact_made_from",
        "artifact_versions WHERE artifact = NEW.artifact AND version = NEW.version",
    ),
];

/// 依頼者と決定権者を持つ対象に共通の列
const HELD: &str = "
  title      TEXT NOT NULL REFERENCES texts DEFERRABLE INITIALLY DEFERRED,
  summary    TEXT REFERENCES texts DEFERRABLE INITIALLY DEFERRED,
  version    INTEGER CHECK (version >= 1),
  used       INTEGER NOT NULL CHECK (used >= coalesce(version, 0)),
  requester  TEXT REFERENCES actors DEFERRABLE INITIALLY DEFERRED,
  owner      TEXT NOT NULL REFERENCES actors DEFERRABLE INITIALLY DEFERRED,
  rev        INTEGER NOT NULL CHECK (rev >= 1),
  ai         TEXT NOT NULL CHECK (ai NOT GLOB '*[^a-z0-9_:,\"{}-]*'),
  external   TEXT NOT NULL CHECK (external IN ('none', 'limited', 'public')),
  made_op    TEXT NOT NULL REFERENCES acts(op_id) DEFERRABLE INITIALLY DEFERRED,
  updated_op TEXT NOT NULL REFERENCES acts(op_id) DEFERRABLE INITIALLY DEFERRED,";

const TABLES: &str = "
CREATE TABLE meta(
  one            INTEGER PRIMARY KEY CHECK (one = 1),
  schema_version INTEGER NOT NULL CHECK (schema_version >= 1),
  generation     TEXT NOT NULL CHECK (length(generation) = 26)
) STRICT;

CREATE TABLE notes(
  one   INTEGER PRIMARY KEY CHECK (one = 1),
  at    INTEGER NOT NULL CHECK (at >= 0),
  sum   TEXT NOT NULL CHECK (length(sum) = 64),
  top   INTEGER NOT NULL CHECK (top >= 0),
  place TEXT NOT NULL CHECK (length(place) = 64)
) STRICT;

CREATE TABLE troubles(
  code TEXT PRIMARY KEY,
  at   INTEGER NOT NULL CHECK (at >= 0)
) STRICT;

CREATE TABLE backup_info(
  one      INTEGER PRIMARY KEY CHECK (one = 1),
  id       TEXT NOT NULL CHECK (length(id) = 26),
  at       INTEGER NOT NULL CHECK (at >= 0),
  by_actor TEXT CHECK (length(by_actor) = 26),
  objects  INTEGER NOT NULL CHECK (objects >= 0)
) STRICT;

CREATE TABLE unsaid(
  no   INTEGER PRIMARY KEY,
  body TEXT NOT NULL CHECK (json_valid(body))
) STRICT;

CREATE TABLE erasing(
  text     TEXT PRIMARY KEY CHECK (length(text) = 26),
  erasures INTEGER NOT NULL CHECK (erasures >= 1),
  body     TEXT
) STRICT;

CREATE TABLE unpacked(
  one INTEGER PRIMARY KEY CHECK (one = 1)
) STRICT;

CREATE TABLE requests(
  op_id  TEXT PRIMARY KEY CHECK (length(op_id) = 26),
  who    BLOB NOT NULL CHECK (length(who) = 32),
  input  BLOB CHECK (length(input) = 32),
  reply  TEXT NOT NULL CHECK (json_valid(reply))
) STRICT;

CREATE TABLE acts(
  seq        INTEGER PRIMARY KEY,
  op_id      TEXT NOT NULL UNIQUE REFERENCES requests DEFERRABLE INITIALLY DEFERRED,
  by_actor   TEXT NOT NULL REFERENCES actors DEFERRABLE INITIALLY DEFERRED,
  decided_by TEXT NOT NULL REFERENCES actors DEFERRABLE INITIALLY DEFERRED,
  channel    TEXT NOT NULL CHECK (channel IN ('cli', 'screen')),
  source     TEXT REFERENCES refs DEFERRABLE INITIALLY DEFERRED,
  at         INTEGER NOT NULL CHECK (at >= 0),
  CHECK (by_actor = decided_by OR source IS NOT NULL)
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
  op_id    TEXT NOT NULL REFERENCES acts(op_id) DEFERRABLE INITIALLY DEFERRED,
  CHECK ((ai IS NULL) = (external IS NULL)),
  UNIQUE (id, of_kind, of_id, field)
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
  op_id      TEXT NOT NULL REFERENCES acts(op_id) DEFERRABLE INITIALLY DEFERRED,
  ended_op   TEXT REFERENCES acts(op_id) DEFERRABLE INITIALLY DEFERRED,
  CHECK ((target IS NULL) = (whole_text IS NOT NULL)),
  CHECK ((unit IS NULL) = (range_from IS NULL) AND (unit IS NULL) = (range_to IS NULL)),
  CHECK (range_from <= range_to),
  UNIQUE (id, from_kind, from_id, role)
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
  op_id      TEXT NOT NULL REFERENCES acts(op_id) DEFERRABLE INITIALLY DEFERRED,
  CHECK (from_value IS NULL OR from_text IS NULL),
  CHECK (to_value IS NULL OR to_text IS NULL)
) STRICT;
CREATE INDEX events_by_obj ON events(obj_kind, obj_id);
CREATE INDEX events_by_op ON events(op_id);

CREATE TABLE actors(
  id         TEXT PRIMARY KEY CHECK (length(id) = 26),
  kind       TEXT NOT NULL CHECK (kind IN ('person', 'agent', 'automation')),
  name       TEXT NOT NULL REFERENCES texts DEFERRABLE INITIALLY DEFERRED,
  admin      INTEGER NOT NULL CHECK (admin = 0 OR (admin = 1 AND kind = 'person')),
  state      TEXT NOT NULL CHECK (state IN ('active', 'retired')),
  rev        INTEGER NOT NULL CHECK (rev >= 1),
  made_op    TEXT NOT NULL REFERENCES acts(op_id) DEFERRABLE INITIALLY DEFERRED,
  updated_op TEXT NOT NULL REFERENCES acts(op_id) DEFERRABLE INITIALLY DEFERRED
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
  made_op    TEXT NOT NULL REFERENCES acts(op_id) DEFERRABLE INITIALLY DEFERRED,
  updated_op TEXT NOT NULL REFERENCES acts(op_id) DEFERRABLE INITIALLY DEFERRED
) STRICT;

CREATE TABLE proxy_reviews(
  id         TEXT PRIMARY KEY CHECK (length(id) = 26),
  decision   TEXT NOT NULL,
  obj_kind   TEXT NOT NULL,
  obj_id     TEXT NOT NULL,
  version    INTEGER CHECK (version >= 1),
  record     TEXT CHECK (length(record) = 26),
  own_result INTEGER NOT NULL CHECK (own_result IN (0, 1)),
  op_id      TEXT NOT NULL REFERENCES acts(op_id) DEFERRABLE INITIALLY DEFERRED,
  ended_op   TEXT CHECK (ended_op <> op_id) REFERENCES acts(op_id) DEFERRABLE INITIALLY DEFERRED,
  result     TEXT CHECK (result IN ('confirmed', 'rejected')),
  end_reason TEXT REFERENCES texts DEFERRABLE INITIALLY DEFERRED,
  CHECK ((ended_op IS NULL) = (result IS NULL)),
  CHECK (ended_op IS NOT NULL OR end_reason IS NULL)
) STRICT;
CREATE INDEX proxy_reviews_by_record ON proxy_reviews(record);

CREATE TABLE goals(
  id       TEXT PRIMARY KEY CHECK (length(id) = 26),
  state    TEXT NOT NULL CHECK (state IN ('candidate', 'active', 'achieved', 'abandoned')),
  assignee TEXT REFERENCES actors DEFERRABLE INITIALLY DEFERRED,
  <held>
  FOREIGN KEY (id, version) REFERENCES goal_versions DEFERRABLE INITIALLY DEFERRED
) STRICT;

CREATE TABLE goal_versions(
  goal         TEXT NOT NULL REFERENCES goals DEFERRABLE INITIALLY DEFERRED,
  version      INTEGER NOT NULL CHECK (version >= 0),
  outcome      TEXT REFERENCES texts DEFERRABLE INITIALLY DEFERRED,
  scope        TEXT REFERENCES texts DEFERRABLE INITIALLY DEFERRED,
  out_of_scope TEXT REFERENCES texts DEFERRABLE INITIALLY DEFERRED,
  op_id        TEXT NOT NULL REFERENCES acts(op_id) DEFERRABLE INITIALLY DEFERRED,
  PRIMARY KEY (goal, version)
) STRICT;

CREATE TABLE goal_version_criteria(
  goal      TEXT NOT NULL,
  version   INTEGER NOT NULL,
  no        INTEGER NOT NULL,
  criterion TEXT NOT NULL,
  revision  INTEGER NOT NULL,
  PRIMARY KEY (goal, version, no),
  UNIQUE (goal, version, criterion),
  FOREIGN KEY (goal, version) REFERENCES goal_versions DEFERRABLE INITIALLY DEFERRED,
  FOREIGN KEY (goal, criterion, revision) REFERENCES criteria(goal, id, revision)
    DEFERRABLE INITIALLY DEFERRED
) STRICT;

CREATE TABLE criteria(
  id       TEXT NOT NULL CHECK (length(id) = 26),
  revision INTEGER NOT NULL CHECK (revision >= 1),
  goal     TEXT NOT NULL REFERENCES goals DEFERRABLE INITIALLY DEFERRED,
  text     TEXT NOT NULL,
  of_kind  TEXT NOT NULL DEFAULT 'goal' CHECK (of_kind = 'goal'),
  field    TEXT NOT NULL DEFAULT 'criterion' CHECK (field = 'criterion'),
  op_id    TEXT NOT NULL REFERENCES acts(op_id) DEFERRABLE INITIALLY DEFERRED,
  PRIMARY KEY (id, revision),
  UNIQUE (goal, id, revision),
  FOREIGN KEY (text, of_kind, goal, field) REFERENCES texts(id, of_kind, of_id, field)
    DEFERRABLE INITIALLY DEFERRED
) STRICT;

CREATE TABLE goal_requirements(
  goal      TEXT NOT NULL,
  criterion TEXT NOT NULL,
  revision  INTEGER NOT NULL,
  no        INTEGER NOT NULL,
  child     TEXT NOT NULL CHECK (child <> goal) REFERENCES goals DEFERRABLE INITIALLY DEFERRED,
  PRIMARY KEY (criterion, revision, no),
  UNIQUE (criterion, revision, child),
  FOREIGN KEY (goal, criterion, revision) REFERENCES criteria(goal, id, revision)
    DEFERRABLE INITIALLY DEFERRED
) STRICT;
CREATE INDEX goal_requirements_by_child ON goal_requirements(child);

CREATE TABLE assessments(
  seq       INTEGER PRIMARY KEY,
  id        TEXT NOT NULL UNIQUE CHECK (length(id) = 26),
  goal      TEXT NOT NULL,
  criterion TEXT NOT NULL,
  revision  INTEGER NOT NULL,
  result    TEXT NOT NULL CHECK (result IN ('met', 'unmet', 'unknown')),
  note      TEXT REFERENCES texts DEFERRABLE INITIALLY DEFERRED,
  op_id     TEXT NOT NULL REFERENCES acts(op_id) DEFERRABLE INITIALLY DEFERRED,
  UNIQUE (id, goal),
  UNIQUE (id, criterion, revision),
  FOREIGN KEY (goal, criterion, revision) REFERENCES criteria(goal, id, revision)
    DEFERRABLE INITIALLY DEFERRED
) STRICT;
CREATE INDEX assessments_by_criterion ON assessments(criterion, revision);

CREATE TABLE assessment_evidence(
  assessment TEXT NOT NULL,
  goal       TEXT NOT NULL,
  no         INTEGER NOT NULL,
  ref        TEXT NOT NULL UNIQUE,
  acceptance TEXT REFERENCES acceptances DEFERRABLE INITIALLY DEFERRED,
  from_kind  TEXT NOT NULL DEFAULT 'goal' CHECK (from_kind = 'goal'),
  role       TEXT NOT NULL DEFAULT 'evidence' CHECK (role = 'evidence'),
  PRIMARY KEY (assessment, no),
  FOREIGN KEY (assessment, goal) REFERENCES assessments(id, goal)
    DEFERRABLE INITIALLY DEFERRED,
  FOREIGN KEY (ref, from_kind, goal, role) REFERENCES refs(id, from_kind, from_id, role)
    DEFERRABLE INITIALLY DEFERRED
) STRICT;
CREATE INDEX assessment_evidence_by_acceptance ON assessment_evidence(acceptance);

CREATE TABLE assessment_children(
  assessment  TEXT NOT NULL,
  criterion   TEXT NOT NULL,
  revision    INTEGER NOT NULL,
  no          INTEGER NOT NULL,
  child       TEXT NOT NULL,
  achievement TEXT NOT NULL,
  PRIMARY KEY (assessment, no),
  UNIQUE (assessment, child),
  FOREIGN KEY (assessment, criterion, revision) REFERENCES assessments(id, criterion, revision)
    DEFERRABLE INITIALLY DEFERRED,
  FOREIGN KEY (criterion, revision, child) REFERENCES goal_requirements(criterion, revision, child)
    DEFERRABLE INITIALLY DEFERRED,
  FOREIGN KEY (achievement, child) REFERENCES achievements(id, goal)
    DEFERRABLE INITIALLY DEFERRED
) STRICT;

CREATE TABLE achievements(
  id         TEXT PRIMARY KEY CHECK (length(id) = 26),
  goal       TEXT NOT NULL,
  version    INTEGER NOT NULL CHECK (version >= 1),
  note       TEXT REFERENCES texts DEFERRABLE INITIALLY DEFERRED,
  op_id      TEXT NOT NULL REFERENCES acts(op_id) DEFERRABLE INITIALLY DEFERRED,
  ended_op   TEXT CHECK (ended_op <> op_id)
    REFERENCES acts(op_id) DEFERRABLE INITIALLY DEFERRED,
  end_reason TEXT REFERENCES texts DEFERRABLE INITIALLY DEFERRED,
  CHECK ((ended_op IS NULL) = (end_reason IS NULL)),
  UNIQUE (id, goal),
  FOREIGN KEY (goal, version) REFERENCES goal_versions DEFERRABLE INITIALLY DEFERRED
) STRICT;
CREATE UNIQUE INDEX one_achievement ON achievements(goal) WHERE ended_op IS NULL;

CREATE TABLE question_groups(
  id    TEXT PRIMARY KEY CHECK (length(id) = 26),
  title TEXT NOT NULL REFERENCES texts DEFERRABLE INITIALLY DEFERRED,
  op_id TEXT NOT NULL REFERENCES acts(op_id) DEFERRABLE INITIALLY DEFERRED,
  UNIQUE (id, op_id)
) STRICT;

CREATE TABLE questions(
  id             TEXT PRIMARY KEY CHECK (length(id) = 26),
  kind           TEXT NOT NULL CHECK (kind IN ('decide', 'fact')),
  to_actor       TEXT REFERENCES actors DEFERRABLE INITIALLY DEFERRED,
  group_id       TEXT,
  state          TEXT NOT NULL CHECK (state IN ('open', 'deferred', 'resolved', 'withdrawn')),
  person_only    INTEGER NOT NULL CHECK (person_only IN (0, 1)),
  deferred_until TEXT REFERENCES texts DEFERRABLE INITIALLY DEFERRED,
  <held>
  CHECK (kind <> 'decide' OR to_actor IS NOT NULL),
  CHECK ((state = 'deferred') = (deferred_until IS NOT NULL)),
  CHECK (version IS NOT NULL),
  FOREIGN KEY (group_id, made_op) REFERENCES question_groups(id, op_id)
    DEFERRABLE INITIALLY DEFERRED,
  FOREIGN KEY (id, version) REFERENCES question_versions DEFERRABLE INITIALLY DEFERRED
) STRICT;
CREATE INDEX questions_by_group ON questions(group_id);

CREATE TABLE question_versions(
  question           TEXT NOT NULL REFERENCES questions DEFERRABLE INITIALLY DEFERRED,
  version            INTEGER NOT NULL CHECK (version >= 1),
  text               TEXT NOT NULL REFERENCES texts DEFERRABLE INITIALLY DEFERRED,
  recommended        INTEGER,
  recommended_reason TEXT REFERENCES texts DEFERRABLE INITIALLY DEFERRED,
  op_id              TEXT NOT NULL REFERENCES acts(op_id) DEFERRABLE INITIALLY DEFERRED,
  PRIMARY KEY (question, version),
  FOREIGN KEY (question, version, recommended) REFERENCES question_options
    DEFERRABLE INITIALLY DEFERRED
) STRICT;

CREATE TABLE question_options(
  question TEXT NOT NULL,
  version  INTEGER NOT NULL,
  no       INTEGER NOT NULL CHECK (no >= 1),
  label    TEXT NOT NULL REFERENCES texts DEFERRABLE INITIALLY DEFERRED,
  text     TEXT REFERENCES texts DEFERRABLE INITIALLY DEFERRED,
  PRIMARY KEY (question, version, no),
  FOREIGN KEY (question, version) REFERENCES question_versions DEFERRABLE INITIALLY DEFERRED
) STRICT;

CREATE TABLE question_targets(
  question  TEXT NOT NULL,
  version   INTEGER NOT NULL,
  no        INTEGER NOT NULL,
  ref       TEXT NOT NULL,
  from_kind TEXT NOT NULL DEFAULT 'question' CHECK (from_kind = 'question'),
  role      TEXT NOT NULL DEFAULT 'target' CHECK (role = 'target'),
  PRIMARY KEY (question, version, no),
  UNIQUE (question, version, ref),
  FOREIGN KEY (question, version) REFERENCES question_versions DEFERRABLE INITIALLY DEFERRED,
  FOREIGN KEY (ref, from_kind, question, role) REFERENCES refs(id, from_kind, from_id, role)
    DEFERRABLE INITIALLY DEFERRED
) STRICT;

CREATE TABLE question_links(
  question TEXT NOT NULL REFERENCES questions DEFERRABLE INITIALLY DEFERRED,
  on_kind  TEXT NOT NULL CHECK (on_kind IN ('goal', 'task')),
  on_id    TEXT NOT NULL,
  op_id    TEXT NOT NULL REFERENCES acts(op_id) DEFERRABLE INITIALLY DEFERRED,
  PRIMARY KEY (question, on_kind, on_id)
) STRICT;
CREATE INDEX question_links_by_on ON question_links(on_kind, on_id);

CREATE TABLE answers(
  seq      INTEGER PRIMARY KEY,
  id       TEXT NOT NULL UNIQUE CHECK (length(id) = 26),
  question TEXT NOT NULL,
  version  INTEGER NOT NULL,
  kind     TEXT NOT NULL CHECK (kind IN ('answer', 'counter')),
  text     TEXT NOT NULL REFERENCES texts DEFERRABLE INITIALLY DEFERRED,
  op_id    TEXT NOT NULL REFERENCES acts(op_id) DEFERRABLE INITIALLY DEFERRED,
  UNIQUE (id, question),
  FOREIGN KEY (question, version) REFERENCES question_versions DEFERRABLE INITIALLY DEFERRED
) STRICT;
CREATE INDEX answers_by_question ON answers(question);

CREATE TABLE answer_evidence(
  answer    TEXT NOT NULL,
  question  TEXT NOT NULL,
  no        INTEGER NOT NULL,
  ref       TEXT NOT NULL UNIQUE,
  from_kind TEXT NOT NULL DEFAULT 'question' CHECK (from_kind = 'question'),
  role      TEXT NOT NULL DEFAULT 'evidence' CHECK (role = 'evidence'),
  PRIMARY KEY (answer, no),
  FOREIGN KEY (answer, question) REFERENCES answers(id, question) DEFERRABLE INITIALLY DEFERRED,
  FOREIGN KEY (ref, from_kind, question, role) REFERENCES refs(id, from_kind, from_id, role)
    DEFERRABLE INITIALLY DEFERRED
) STRICT;

CREATE TABLE conclusions(
  id             TEXT PRIMARY KEY CHECK (length(id) = 26),
  question       TEXT NOT NULL,
  version        INTEGER NOT NULL,
  choice         INTEGER,
  text           TEXT REFERENCES texts DEFERRABLE INITIALLY DEFERRED,
  scope          TEXT REFERENCES texts DEFERRABLE INITIALLY DEFERRED,
  for_old_target INTEGER NOT NULL CHECK (for_old_target IN (0, 1)),
  on_behalf_of   TEXT REFERENCES actors DEFERRABLE INITIALLY DEFERRED,
  op_id          TEXT NOT NULL REFERENCES acts(op_id) DEFERRABLE INITIALLY DEFERRED,
  UNIQUE (question, version),
  UNIQUE (id, question),
  CHECK (choice IS NOT NULL OR text IS NOT NULL),
  FOREIGN KEY (question, version) REFERENCES question_versions DEFERRABLE INITIALLY DEFERRED,
  FOREIGN KEY (question, version, choice) REFERENCES question_options
    DEFERRABLE INITIALLY DEFERRED
) STRICT;

CREATE TABLE conclusion_evidence(
  conclusion TEXT NOT NULL,
  question   TEXT NOT NULL,
  no         INTEGER NOT NULL,
  ref        TEXT NOT NULL UNIQUE,
  from_kind  TEXT NOT NULL DEFAULT 'question' CHECK (from_kind = 'question'),
  role       TEXT NOT NULL DEFAULT 'evidence' CHECK (role = 'evidence'),
  PRIMARY KEY (conclusion, no),
  FOREIGN KEY (conclusion, question) REFERENCES conclusions(id, question)
    DEFERRABLE INITIALLY DEFERRED,
  FOREIGN KEY (ref, from_kind, question, role) REFERENCES refs(id, from_kind, from_id, role)
    DEFERRABLE INITIALLY DEFERRED
) STRICT;

CREATE TABLE tasks(
  id       TEXT PRIMARY KEY CHECK (length(id) = 26),
  state    TEXT NOT NULL CHECK (state IN ('draft', 'ready', 'in_progress', 'in_review', 'done',
                                          'cancelled')),
  assignee TEXT REFERENCES actors DEFERRABLE INITIALLY DEFERRED,
  parent   TEXT CHECK (parent <> id) REFERENCES tasks DEFERRABLE INITIALLY DEFERRED,
  in_review TEXT,
  <held>
  CHECK ((state = 'in_review') = (in_review IS NOT NULL)),
  FOREIGN KEY (id, version) REFERENCES task_versions DEFERRABLE INITIALLY DEFERRED,
  FOREIGN KEY (in_review, id) REFERENCES reports(id, task) DEFERRABLE INITIALLY DEFERRED
) STRICT;
CREATE INDEX tasks_by_parent ON tasks(parent);

CREATE TABLE runs(
  id           TEXT PRIMARY KEY CHECK (length(id) = 26),
  task         TEXT NOT NULL,
  task_version INTEGER NOT NULL CHECK (task_version >= 1),
  executor     TEXT NOT NULL REFERENCES actors DEFERRABLE INITIALLY DEFERRED,
  state        TEXT NOT NULL CHECK (state IN ('running', 'succeeded', 'failed', 'interrupted',
                                              'unknown')),
  ended_at     INTEGER CHECK (ended_at >= 0),
  rev          INTEGER NOT NULL CHECK (rev >= 1),
  made_op      TEXT NOT NULL REFERENCES acts(op_id) DEFERRABLE INITIALLY DEFERRED,
  updated_op   TEXT NOT NULL REFERENCES acts(op_id) DEFERRABLE INITIALLY DEFERRED,
  CHECK (state = 'unknown' OR (state = 'running') = (ended_at IS NULL)),
  UNIQUE (id, task, task_version, executor, state),
  FOREIGN KEY (task, task_version) REFERENCES task_versions DEFERRABLE INITIALLY DEFERRED
) STRICT;
CREATE INDEX runs_by_task ON runs(task);
CREATE UNIQUE INDEX one_running ON runs(task) WHERE state = 'running';

CREATE TABLE reports(
  id            TEXT PRIMARY KEY CHECK (length(id) = 26),
  task          TEXT NOT NULL REFERENCES tasks DEFERRABLE INITIALLY DEFERRED,
  task_version  INTEGER NOT NULL,
  run           TEXT NOT NULL,
  executor      TEXT NOT NULL,
  result        TEXT NOT NULL CHECK (result IN ('succeeded', 'failed', 'interrupted')),
  summary       TEXT NOT NULL REFERENCES texts DEFERRABLE INITIALLY DEFERRED,
  body          TEXT NOT NULL REFERENCES texts DEFERRABLE INITIALLY DEFERRED,
  checked       TEXT REFERENCES texts DEFERRABLE INITIALLY DEFERRED,
  unchecked     TEXT REFERENCES texts DEFERRABLE INITIALLY DEFERRED,
  corrects      TEXT CHECK (corrects <> id),
  state         TEXT NOT NULL CHECK (state IN ('pending', 'accepted', 'returned', 'corrected',
                                               'recorded')),
  corrected_by  TEXT,
  rev           INTEGER NOT NULL CHECK (rev >= 1),
  ai            TEXT NOT NULL CHECK (ai NOT GLOB '*[^a-z0-9_:,\"{}-]*'),
  external      TEXT NOT NULL CHECK (external IN ('none', 'limited', 'public')),
  returned_op   TEXT REFERENCES acts(op_id) DEFERRABLE INITIALLY DEFERRED,
  return_kind   TEXT CHECK (return_kind IN ('returned', 'withdrawn')),
  return_reason TEXT REFERENCES texts DEFERRABLE INITIALLY DEFERRED,
  made_op       TEXT NOT NULL REFERENCES acts(op_id) DEFERRABLE INITIALLY DEFERRED,
  updated_op    TEXT NOT NULL REFERENCES acts(op_id) DEFERRABLE INITIALLY DEFERRED,
  CHECK (state <> 'corrected' OR corrected_by IS NOT NULL),
  CHECK (state NOT IN ('pending', 'accepted') OR result = 'succeeded'),
  CHECK ((returned_op IS NULL) = (return_kind IS NULL)
         AND (returned_op IS NULL) = (return_reason IS NULL)),
  UNIQUE (id, task),
  UNIQUE (id, task, task_version),
  UNIQUE (id, run),
  UNIQUE (id, corrects),
  FOREIGN KEY (run, task, task_version, executor, result)
    REFERENCES runs(id, task, task_version, executor, state) DEFERRABLE INITIALLY DEFERRED,
  FOREIGN KEY (corrects, run) REFERENCES reports(id, run) DEFERRABLE INITIALLY DEFERRED,
  FOREIGN KEY (corrected_by, id) REFERENCES reports(id, corrects) DEFERRABLE INITIALLY DEFERRED
) STRICT;
CREATE INDEX reports_by_task ON reports(task);
CREATE UNIQUE INDEX one_first_report ON reports(run) WHERE corrects IS NULL;
CREATE UNIQUE INDEX one_correction ON reports(corrects);

CREATE TABLE run_artifacts(
  report   TEXT NOT NULL REFERENCES reports DEFERRABLE INITIALLY DEFERRED,
  no       INTEGER NOT NULL,
  artifact TEXT NOT NULL,
  version  INTEGER NOT NULL,
  PRIMARY KEY (report, no),
  UNIQUE (report, artifact, version),
  FOREIGN KEY (artifact, version) REFERENCES artifact_versions DEFERRABLE INITIALLY DEFERRED
) STRICT;
CREATE TABLE report_checks(
  report    TEXT NOT NULL,
  task      TEXT NOT NULL,
  version   INTEGER NOT NULL,
  condition TEXT NOT NULL,
  result    TEXT NOT NULL CHECK (result IN ('met', 'unmet', 'unknown')),
  how       TEXT,
  of_kind   TEXT NOT NULL DEFAULT 'report' CHECK (of_kind = 'report'),
  field     TEXT NOT NULL DEFAULT 'how' CHECK (field = 'how'),
  PRIMARY KEY (report, condition),
  FOREIGN KEY (report, task, version) REFERENCES reports(id, task, task_version)
    DEFERRABLE INITIALLY DEFERRED,
  FOREIGN KEY (task, version, condition) REFERENCES acceptance_conditions(task, version, id)
    DEFERRABLE INITIALLY DEFERRED,
  FOREIGN KEY (how, of_kind, report, field) REFERENCES texts(id, of_kind, of_id, field)
    DEFERRABLE INITIALLY DEFERRED
) STRICT;

CREATE INDEX run_artifacts_by_artifact ON run_artifacts(artifact, version);

CREATE TABLE acceptances(
  id             TEXT PRIMARY KEY CHECK (length(id) = 26),
  task           TEXT NOT NULL,
  task_version   INTEGER NOT NULL,
  report         TEXT NOT NULL,
  report_version INTEGER NOT NULL,
  meets_current  INTEGER NOT NULL CHECK (meets_current IN (0, 1)),
  own_result     INTEGER NOT NULL CHECK (own_result IN (0, 1)),
  by_entrusted   INTEGER NOT NULL CHECK (by_entrusted IN (0, 1)),
  note           TEXT REFERENCES texts DEFERRABLE INITIALLY DEFERRED,
  op_id          TEXT NOT NULL REFERENCES acts(op_id) DEFERRABLE INITIALLY DEFERRED,
  ended_op       TEXT CHECK (ended_op <> op_id) REFERENCES acts(op_id) DEFERRABLE INITIALLY DEFERRED,
  end_reason     TEXT REFERENCES texts DEFERRABLE INITIALLY DEFERRED,
  CHECK (report_version = task_version OR meets_current = 1),
  CHECK (ended_op IS NOT NULL OR end_reason IS NULL),
  FOREIGN KEY (task, task_version) REFERENCES task_versions DEFERRABLE INITIALLY DEFERRED,
  FOREIGN KEY (report, task, report_version) REFERENCES reports(id, task, task_version)
    DEFERRABLE INITIALLY DEFERRED
) STRICT;
CREATE INDEX acceptances_by_task ON acceptances(task);
CREATE UNIQUE INDEX one_acceptance ON acceptances(task) WHERE ended_op IS NULL;

CREATE TABLE task_versions(
  task           TEXT NOT NULL REFERENCES tasks DEFERRABLE INITIALLY DEFERRED,
  version        INTEGER NOT NULL CHECK (version >= 0),
  purpose        TEXT REFERENCES texts DEFERRABLE INITIALLY DEFERRED,
  scope          TEXT REFERENCES texts DEFERRABLE INITIALLY DEFERRED,
  out_of_scope   TEXT REFERENCES texts DEFERRABLE INITIALLY DEFERRED,
  integrate_into TEXT REFERENCES texts DEFERRABLE INITIALLY DEFERRED,
  op_id          TEXT NOT NULL REFERENCES acts(op_id) DEFERRABLE INITIALLY DEFERRED,
  PRIMARY KEY (task, version)
) STRICT;

CREATE TABLE conditions(
  id   TEXT PRIMARY KEY CHECK (length(id) = 26),
  task TEXT NOT NULL REFERENCES tasks DEFERRABLE INITIALLY DEFERRED,
  UNIQUE (id, task)
) STRICT;

CREATE TABLE acceptance_conditions(
  task    TEXT NOT NULL,
  version INTEGER NOT NULL,
  no      INTEGER NOT NULL,
  id      TEXT NOT NULL,
  text    TEXT NOT NULL,
  of_kind TEXT NOT NULL DEFAULT 'task' CHECK (of_kind = 'task'),
  field   TEXT NOT NULL DEFAULT 'condition' CHECK (field = 'condition'),
  PRIMARY KEY (task, version, no),
  UNIQUE (task, version, id),
  FOREIGN KEY (task, version) REFERENCES task_versions DEFERRABLE INITIALLY DEFERRED,
  FOREIGN KEY (id, task) REFERENCES conditions(id, task) DEFERRABLE INITIALLY DEFERRED,
  FOREIGN KEY (text, of_kind, task, field) REFERENCES texts(id, of_kind, of_id, field)
    DEFERRABLE INITIALLY DEFERRED
) STRICT;

CREATE TABLE task_inputs(
  task      TEXT NOT NULL,
  version   INTEGER NOT NULL,
  no        INTEGER NOT NULL,
  ref       TEXT NOT NULL,
  from_kind TEXT NOT NULL DEFAULT 'task' CHECK (from_kind = 'task'),
  role      TEXT NOT NULL DEFAULT 'input' CHECK (role = 'input'),
  PRIMARY KEY (task, version, no),
  UNIQUE (task, version, ref),
  FOREIGN KEY (task, version) REFERENCES task_versions DEFERRABLE INITIALLY DEFERRED,
  FOREIGN KEY (ref, from_kind, task, role) REFERENCES refs(id, from_kind, from_id, role)
    DEFERRABLE INITIALLY DEFERRED
) STRICT;
CREATE INDEX task_inputs_by_ref ON task_inputs(ref);

CREATE TABLE task_dependencies(
  task    TEXT NOT NULL REFERENCES tasks DEFERRABLE INITIALLY DEFERRED,
  on_task TEXT NOT NULL CHECK (on_task <> task) REFERENCES tasks DEFERRABLE INITIALLY DEFERRED,
  into_text TEXT REFERENCES texts DEFERRABLE INITIALLY DEFERRED,
  op_id   TEXT NOT NULL REFERENCES acts(op_id) DEFERRABLE INITIALLY DEFERRED,
  PRIMARY KEY (task, on_task)
) STRICT;
CREATE INDEX task_dependencies_by_on ON task_dependencies(on_task);

CREATE TABLE task_waits(
  id       TEXT PRIMARY KEY CHECK (length(id) = 26),
  task     TEXT NOT NULL REFERENCES tasks DEFERRABLE INITIALLY DEFERRED,
  question TEXT REFERENCES questions DEFERRABLE INITIALLY DEFERRED,
  text     TEXT REFERENCES texts DEFERRABLE INITIALLY DEFERRED,
  blocks   INTEGER NOT NULL CHECK (blocks IN (0, 1)),
  op_id    TEXT NOT NULL REFERENCES acts(op_id) DEFERRABLE INITIALLY DEFERRED,
  ended_op TEXT REFERENCES acts(op_id) DEFERRABLE INITIALLY DEFERRED
) STRICT;
CREATE INDEX task_waits_by_task ON task_waits(task);

CREATE TABLE assignments(
  seq      INTEGER PRIMARY KEY,
  on_kind  TEXT NOT NULL CHECK (on_kind IN ('goal', 'task')),
  on_id    TEXT NOT NULL,
  to_actor TEXT REFERENCES actors DEFERRABLE INITIALLY DEFERRED,
  op_id    TEXT NOT NULL REFERENCES acts(op_id) DEFERRABLE INITIALLY DEFERRED
) STRICT;
CREATE INDEX assignments_by_on ON assignments(on_kind, on_id);

CREATE TABLE project_links(
  project  TEXT NOT NULL REFERENCES projects DEFERRABLE INITIALLY DEFERRED,
  obj_kind TEXT NOT NULL CHECK (obj_kind IN ('goal', 'question', 'task', 'artifact', 'doc')),
  obj_id   TEXT NOT NULL,
  op_id    TEXT NOT NULL REFERENCES acts(op_id) DEFERRABLE INITIALLY DEFERRED,
  PRIMARY KEY (project, obj_kind, obj_id)
) STRICT;
CREATE INDEX project_links_by_obj ON project_links(obj_kind, obj_id);

CREATE TABLE task_goals(
  task  TEXT NOT NULL REFERENCES tasks DEFERRABLE INITIALLY DEFERRED,
  goal  TEXT NOT NULL REFERENCES goals DEFERRABLE INITIALLY DEFERRED,
  op_id TEXT NOT NULL REFERENCES acts(op_id) DEFERRABLE INITIALLY DEFERRED,
  PRIMARY KEY (task, goal)
) STRICT;
CREATE INDEX task_goals_by_goal ON task_goals(goal);

CREATE TABLE documents(
  id          TEXT PRIMARY KEY CHECK (length(id) = 26),
  state       TEXT NOT NULL CHECK (state IN ('draft', 'current', 'replaced', 'rejected')),
  replaced_by TEXT CHECK (replaced_by <> id) REFERENCES documents DEFERRABLE INITIALLY DEFERRED,
  <held>
  CHECK ((state = 'replaced') = (replaced_by IS NOT NULL)),
  FOREIGN KEY (id, version) REFERENCES document_versions DEFERRABLE INITIALLY DEFERRED
) STRICT;

CREATE TABLE document_versions(
  doc     TEXT NOT NULL REFERENCES documents DEFERRABLE INITIALLY DEFERRED,
  version INTEGER NOT NULL CHECK (version >= 1),
  body    TEXT NOT NULL REFERENCES texts DEFERRABLE INITIALLY DEFERRED,
  note    TEXT REFERENCES texts DEFERRABLE INITIALLY DEFERRED,
  op_id   TEXT NOT NULL REFERENCES acts(op_id) DEFERRABLE INITIALLY DEFERRED,
  PRIMARY KEY (doc, version)
) STRICT;

CREATE TABLE artifacts(
  id    TEXT PRIMARY KEY CHECK (length(id) = 26),
  kind  TEXT NOT NULL REFERENCES texts DEFERRABLE INITIALLY DEFERRED,
  state TEXT NOT NULL CHECK (state IN ('available', 'unverified', 'lost')),
  <held>
  CHECK (version IS NOT NULL),
  FOREIGN KEY (id, version) REFERENCES artifact_versions DEFERRABLE INITIALLY DEFERRED
) STRICT;

CREATE TABLE artifact_versions(
  artifact     TEXT NOT NULL REFERENCES artifacts DEFERRABLE INITIALLY DEFERRED,
  version      INTEGER NOT NULL CHECK (version >= 1),
  place        TEXT REFERENCES texts DEFERRABLE INITIALLY DEFERRED,
  digest       TEXT REFERENCES texts DEFERRABLE INITIALLY DEFERRED,
  availability TEXT NOT NULL CHECK (availability IN ('available', 'unverified', 'lost')),
  made_by      TEXT REFERENCES runs DEFERRABLE INITIALLY DEFERRED,
  op_id        TEXT NOT NULL REFERENCES acts(op_id) DEFERRABLE INITIALLY DEFERRED,
  PRIMARY KEY (artifact, version)
) STRICT;

CREATE TABLE artifact_made_from(
  artifact  TEXT NOT NULL,
  version   INTEGER NOT NULL,
  no        INTEGER NOT NULL,
  ref       TEXT NOT NULL UNIQUE,
  from_kind TEXT NOT NULL DEFAULT 'artifact' CHECK (from_kind = 'artifact'),
  role      TEXT NOT NULL DEFAULT 'made_from' CHECK (role = 'made_from'),
  PRIMARY KEY (artifact, version, no),
  FOREIGN KEY (artifact, version) REFERENCES artifact_versions DEFERRABLE INITIALLY DEFERRED,
  FOREIGN KEY (ref, from_kind, artifact, role) REFERENCES refs(id, from_kind, from_id, role)
    DEFERRABLE INITIALLY DEFERRED
) STRICT;

CREATE TABLE integrations(
  seq        INTEGER PRIMARY KEY,
  artifact   TEXT NOT NULL,
  version    INTEGER NOT NULL,
  into_text  TEXT NOT NULL REFERENCES texts DEFERRABLE INITIALLY DEFERRED,
  integrated TEXT NOT NULL UNIQUE,
  from_kind  TEXT NOT NULL DEFAULT 'artifact' CHECK (from_kind = 'artifact'),
  role       TEXT NOT NULL DEFAULT 'integrated_as' CHECK (role = 'integrated_as'),
  op_id      TEXT NOT NULL REFERENCES acts(op_id) DEFERRABLE INITIALLY DEFERRED,
  FOREIGN KEY (artifact, version) REFERENCES artifact_versions DEFERRABLE INITIALLY DEFERRED,
  FOREIGN KEY (integrated, from_kind, artifact, role)
    REFERENCES refs(id, from_kind, from_id, role) DEFERRABLE INITIALLY DEFERRED
) STRICT;
CREATE INDEX integrations_by_artifact ON integrations(artifact, version);

CREATE TABLE grants(
  id           TEXT PRIMARY KEY CHECK (length(id) = 26),
  on_kind      TEXT NOT NULL CHECK (on_kind IN ('goal', 'task', 'doc')),
  on_id        TEXT NOT NULL,
  power        TEXT NOT NULL CHECK (power IN ('manage', 'plan', 'accept', 'achieve', 'answer')),
  to_actor     TEXT NOT NULL REFERENCES actors DEFERRABLE INITIALLY DEFERRED,
  may_delegate INTEGER NOT NULL CHECK (may_delegate IN (0, 1)),
  on_behalf_of TEXT REFERENCES actors DEFERRABLE INITIALLY DEFERRED,
  op_id        TEXT NOT NULL REFERENCES acts(op_id) DEFERRABLE INITIALLY DEFERRED,
  ended_op     TEXT REFERENCES acts(op_id) DEFERRABLE INITIALLY DEFERRED,
  end_reason   TEXT REFERENCES texts DEFERRABLE INITIALLY DEFERRED,
  CHECK ((power = 'answer') = (on_behalf_of IS NOT NULL)),
  CHECK (ended_op IS NOT NULL OR end_reason IS NULL)
) STRICT;
CREATE INDEX grants_by_on ON grants(on_kind, on_id);

CREATE TABLE own_result_permits(
  id         TEXT PRIMARY KEY CHECK (length(id) = 26),
  task       TEXT NOT NULL REFERENCES tasks DEFERRABLE INITIALLY DEFERRED,
  to_actor   TEXT NOT NULL REFERENCES actors DEFERRABLE INITIALLY DEFERRED,
  op_id      TEXT NOT NULL REFERENCES acts(op_id) DEFERRABLE INITIALLY DEFERRED,
  ended_op   TEXT REFERENCES acts(op_id) DEFERRABLE INITIALLY DEFERRED,
  end_reason TEXT REFERENCES texts DEFERRABLE INITIALLY DEFERRED,
  CHECK (ended_op IS NOT NULL OR end_reason IS NULL)
) STRICT;
CREATE INDEX own_result_permits_by_task ON own_result_permits(task);

CREATE TABLE entrustments(
  seq        INTEGER PRIMARY KEY,
  from_actor TEXT NOT NULL REFERENCES actors DEFERRABLE INITIALLY DEFERRED,
  to_actor   TEXT NOT NULL REFERENCES actors DEFERRABLE INITIALLY DEFERRED,
  reason     TEXT NOT NULL CHECK (reason IN ('grant', 'assignment', 'below')),
  op_id      TEXT NOT NULL REFERENCES acts(op_id) DEFERRABLE INITIALLY DEFERRED,
  UNIQUE (from_actor, to_actor),
  CHECK (from_actor <> to_actor)
) STRICT;

CREATE TRIGGER texts_fixed BEFORE UPDATE OF id, of_kind, of_id, field, ai, external, op_id ON texts
BEGIN SELECT RAISE(ABORT, '書き換えられない列'); END;
CREATE TRIGGER texts_erased BEFORE UPDATE OF body, erasures ON texts
WHEN NEW.erasures <= OLD.erasures
BEGIN SELECT RAISE(ABORT, '本文を変えたら、消去の回数を増やす'); END;
CREATE TRIGGER requests_fixed BEFORE UPDATE OF op_id, who, reply ON requests
BEGIN SELECT RAISE(ABORT, '書き換えられない列'); END;
CREATE TRIGGER requests_input BEFORE UPDATE OF input ON requests WHEN NEW.input IS NOT NULL
BEGIN SELECT RAISE(ABORT, '消去のほかは書き換えられない'); END;
CREATE TRIGGER actors_kind BEFORE UPDATE OF kind ON actors
BEGIN SELECT RAISE(ABORT, '書き換えられない列'); END;
CREATE TRIGGER questions_fixed BEFORE UPDATE OF kind, to_actor, group_id ON questions
BEGIN SELECT RAISE(ABORT, '書き換えられない列'); END;
CREATE TRIGGER artifacts_kind BEFORE UPDATE OF kind ON artifacts
BEGIN SELECT RAISE(ABORT, '書き換えられない列'); END;
CREATE TRIGGER acceptances_fixed
BEFORE UPDATE OF id, task, task_version, report, report_version, meets_current, own_result,
                 by_entrusted, note, op_id ON acceptances
BEGIN SELECT RAISE(ABORT, '書き換えられない列'); END;
CREATE TRIGGER achievements_fixed
BEFORE UPDATE OF id, goal, version, note, op_id ON achievements
BEGIN SELECT RAISE(ABORT, '書き換えられない列'); END;
CREATE TRIGGER proxy_reviews_fixed
BEFORE UPDATE OF id, decision, obj_kind, obj_id, version, record, own_result, op_id
ON proxy_reviews
BEGIN SELECT RAISE(ABORT, '書き換えられない列'); END;
CREATE TRIGGER grants_fixed
BEFORE UPDATE OF id, on_kind, on_id, power, to_actor, may_delegate, on_behalf_of, op_id ON grants
BEGIN SELECT RAISE(ABORT, '書き換えられない列'); END;
CREATE TRIGGER own_result_permits_fixed
BEFORE UPDATE OF id, task, to_actor, op_id ON own_result_permits
BEGIN SELECT RAISE(ABORT, '書き換えられない列'); END;
CREATE TRIGGER task_waits_fixed BEFORE UPDATE OF id, task, question, text, blocks, op_id ON task_waits
BEGIN SELECT RAISE(ABORT, '書き換えられない列'); END;
CREATE TRIGGER refs_fixed
BEFORE UPDATE OF id, from_kind, from_id, role, target, version, unit, range_from, range_to,
                 path_text, spot_text, whole_text, op_id ON refs
BEGIN SELECT RAISE(ABORT, '書き換えられない列'); END;
CREATE TRIGGER refs_input BEFORE UPDATE OF ended_op ON refs
WHEN NEW.ended_op IS NOT NULL AND OLD.role NOT IN ('related', 'reflected_in')
 AND ((OLD.from_kind, OLD.role) <> ('task', 'input')
      OR EXISTS (SELECT 1 FROM task_inputs WHERE ref = OLD.id AND version > 0))
BEGIN SELECT RAISE(ABORT, '外せるのは、結び付きと、決まった版が使っていない資料だけ'); END;
CREATE TRIGGER task_inputs_ended BEFORE INSERT ON task_inputs
WHEN EXISTS (SELECT 1 FROM refs WHERE id = NEW.ref AND ended_op IS NOT NULL)
BEGIN SELECT RAISE(ABORT, '外した資料は、もう使えない'); END;
CREATE TRIGGER runs_fixed BEFORE UPDATE OF task, task_version, executor ON runs
BEGIN SELECT RAISE(ABORT, '書き換えられない列'); END;
CREATE TRIGGER runs_result BEFORE UPDATE OF state, ended_at ON runs
WHEN (NEW.state, NEW.ended_at) IS NOT (OLD.state, OLD.ended_at)
 AND (NEW.state = 'running' OR OLD.state IN ('succeeded', 'failed', 'interrupted'))
BEGIN SELECT RAISE(ABORT, '決まった結果は変えられない'); END;
CREATE TRIGGER reports_fixed
BEFORE UPDATE OF task, task_version, run, executor, result, summary, body, checked, unchecked,
                 corrects ON reports
BEGIN SELECT RAISE(ABORT, '書き換えられない列'); END;
CREATE TRIGGER reports_state BEFORE UPDATE OF state ON reports
WHEN NEW.state <> OLD.state AND OLD.state IN ('returned', 'corrected', 'recorded')
BEGIN SELECT RAISE(ABORT, '終わった報告の状態は変えられない'); END;
CREATE TRIGGER reports_corrected BEFORE UPDATE OF corrected_by ON reports
WHEN OLD.corrected_by IS NOT NULL AND NEW.corrected_by IS NOT OLD.corrected_by
BEGIN SELECT RAISE(ABORT, '訂正は一度だけ'); END;
CREATE TRIGGER reports_returned
BEFORE UPDATE OF returned_op, return_kind, return_reason ON reports
WHEN OLD.returned_op IS NOT NULL
BEGIN SELECT RAISE(ABORT, '差し戻しは一度だけ'); END;
CREATE TRIGGER criteria_goal BEFORE INSERT ON criteria
WHEN EXISTS (SELECT 1 FROM criteria WHERE id = NEW.id AND goal <> NEW.goal)
BEGIN SELECT RAISE(ABORT, 'ほかの目標の条件のID'); END;
CREATE TRIGGER grants_id BEFORE INSERT ON grants
WHEN EXISTS (SELECT 1 FROM own_result_permits WHERE id = NEW.id)
BEGIN SELECT RAISE(ABORT, '許可と同じID'); END;
CREATE TRIGGER own_result_permits_id BEFORE INSERT ON own_result_permits
WHEN EXISTS (SELECT 1 FROM grants WHERE id = NEW.id)
BEGIN SELECT RAISE(ABORT, '権利と同じID'); END;
";

/// 全部の表を作るSQL
pub(crate) fn schema() -> String {
    let mut sql = TABLES.replace("<held>", HELD.trim());
    let mut refuse = |name: &str, when: &str, table: &str| {
        sql += &format!(
            "CREATE TRIGGER {table}_{name} BEFORE {when}
             BEGIN SELECT RAISE(ABORT, '残した行は変えられない'); END;\n"
        );
    };
    let kept = ["texts", "requests"];
    for table in APPENDED.iter().chain(&OBJECTS).chain(&ENDED).chain(&kept) {
        refuse("no_delete", &format!("DELETE ON {table}"), table);
    }
    for table in APPENDED.iter().chain(&LINKS).chain(&DEFINITIONS) {
        refuse("no_update", &format!("UPDATE ON {table}"), table);
    }
    for table in OBJECTS {
        let when = format!("UPDATE OF id, made_op ON {table}");
        refuse("fixed_id", &when, table);
    }
    for table in ENDED {
        let when = format!("UPDATE ON {table} WHEN OLD.ended_op IS NOT NULL");
        refuse("ended", &when, table);
    }
    for table in DEFINITIONS {
        let when = format!("DELETE ON {table} WHEN OLD.version > 0");
        refuse("no_delete", &when, table);
    }
    for (table, owner) in LISTS {
        let when = format!("INSERT ON {table} WHEN EXISTS (SELECT 1 FROM {owner})");
        refuse("closed", &when, table);
    }
    sql
}
