----------------------------- MODULE WmhRestore ----------------------------
(***************************************************************************)
(* WMH: numbers after going back to a backup.                              *)
(* It states the intended design of docs/detail.md (chapter 12, WMH-36).   *)
(*                                                                         *)
(* One record.  Every version ever made may be held by someone outside     *)
(* (another product keeps "@3" as evidence).  After a restore, such a      *)
(* reference must open the same content or be told "lost"; it must never   *)
(* open other content.  The update number (rev) follows the same rule, so  *)
(* it is not shown apart.                                                  *)
(*                                                                         *)
(* The record may be missing from the database: a backup may be older than *)
(* the record, and a newer backup may bring it back later.                 *)
(*                                                                         *)
(* now counts days from a fixed date, the same for every backup.  PerDay:  *)
(* at most Day versions are made in one day.                               *)
(*                                                                         *)
(* mark is the highest number that may be used, kept beside the backups.   *)
(* It is moved ahead, by Day at a time, before a number above it is used.  *)
(*                                                                         *)
(* Going back has three steps: read the last database (when it can be      *)
(* read) and mark, write the new mark, write the backup's content back.    *)
(* A change, a backup and a restore take the same key, a file outside the  *)
(* database, so that none of them starts while another is under way.       *)
(*                                                                         *)
(* Rule: the next number when the last database cannot be read, or does    *)
(* not hold the record.                                                    *)
(*   "ahead" the design: from mark.                                        *)
(*   "days"  mark is only the highest number used, written when a backup   *)
(*           is made or restored; from it, or the backup's number, Gap for *)
(*           every day since the backup and Gap more.                      *)
(*   "gap"   only Gap more than the backup's number.                       *)
(*   "none"  go on from the backup.                                        *)
(* When the last database holds the record, its last number is carried     *)
(* over (not with "none").                                                 *)
(*                                                                         *)
(* Stale: a backup may have been carried to another place, where only the  *)
(* mark copied with it is at hand.  Then the next number is taken from the *)
(* date: Gap for every day since the fixed date.  Gap is more than all the *)
(* numbers a day can use up, those skipped by other restores included, so  *)
(* a later restore is ahead of an earlier one, whichever copies they use.  *)
(*                                                                         *)
(* Weak names the rules left out on purpose:                               *)
(*   "each-record"  a database that can be read is believed even for a     *)
(*                  record it does not hold                                *)
(*   "others-wait"  changes are let in between the two steps of going back *)
(*   "mark-first"   mark is written after the content was written back     *)
(*   "limit-first"  numbers above mark are used before mark is moved       *)
(*   "one-restore"  the sign "going back" is kept in the database, not in  *)
(*                  a key outside: a second restore can start while the    *)
(*                  database cannot be read                                *)
(*   "since-backup" days are counted from the backup, on top of its mark:  *)
(*                  a newer copy skips less than an older one did          *)
(*   "same-time"    two restores may start at the same moment              *)
(***************************************************************************)
EXTENDS Naturals, FiniteSets

CONSTANTS MaxNow, MaxBackups, MaxRestores, MaxMade, Gap, Day, PerDay, Rule, Stale, Weak

VARIABLES
  live,      \* versions in the database: set of <<number, content>>; {} when the record is not there
  last,      \* highest number of the record that must not be used again; 0 when it is not there
  backups,   \* set of [live, last, at, mark, place]
  mark,
  held,      \* every <<number, content>> ever made
  made,      \* number of contents made so far (contents are never equal)
  now, today, restores,
  ok,        \* the database can be read
  place,     \* where the database and mark are; a copy taken elsewhere starts a new one
  going      \* restores under way: set of [no, live, last, mark, at, signed, moved]; at: "read", "noted" or "back"

vars == <<live, last, backups, mark, held, made, now, today, restores, ok, place, going>>
Max(a, b) == IF a > b THEN a ELSE b
Off(w) == w \in Weak

Init ==
  /\ live = {} /\ last = 0 /\ held = {} /\ made = 0 /\ mark = 0
  /\ backups = {} /\ now = 0 /\ today = 0 /\ restores = 0 /\ ok = TRUE /\ place = 0 /\ going = {}

\* The key is free.  Without the key outside, a restore that found the
\* database unreadable is seen by nobody.
Free == ok /\ \/ Off("others-wait")
              \/ \A g \in going : g.at = "back" \/ (Off("one-restore") /\ ~g.signed)

\* The database can no longer be read.
Break == ok /\ ok' = FALSE /\ UNCHANGED <<live, last, backups, mark, held, made, now, today, restores, going, place>>

\* The first version makes the record; its ID is never used for another.
Revise ==
  /\ Free /\ (live # {} \/ made = 0)
  /\ made < MaxMade /\ (PerDay => today < Day) /\ today' = IF PerDay THEN today + 1 ELSE 0
  /\ (Rule = "ahead" /\ ~Off("limit-first")) => last + 1 <= mark
  /\ made' = made + 1 /\ last' = last + 1
  /\ live' = live \cup {<<last + 1, made + 1>>} /\ held' = held \cup {<<last + 1, made + 1>>}
  /\ UNCHANGED <<backups, mark, now, restores, ok, going, place>>

\* Before a number above mark is used, mark is moved ahead and on the disk.
Extend ==
  /\ Rule = "ahead" /\ Free /\ last + 1 > mark /\ mark' = mark + Day
  /\ UNCHANGED <<live, last, backups, held, made, now, today, restores, ok, going, place>>

NextDay ==
  /\ now < MaxNow /\ now' = now + 1 /\ today' = 0
  /\ UNCHANGED <<live, last, backups, mark, held, made, restores, ok, going, place>>

Backup ==
  /\ Free /\ Cardinality(backups) < MaxBackups
  /\ mark' = IF Rule = "ahead" THEN mark ELSE Max(mark, last)
  /\ backups' = backups \cup {[live |-> live, last |-> last, at |-> now, mark |-> mark', place |-> place]}
  /\ UNCHANGED <<live, last, held, made, now, today, restores, ok, going, place>>

MayStart == going = {} \/ (Off("one-restore") /\ Cardinality(going) < 2 /\ (ok => \A g \in going : ~g.signed))

Read(b, old) ==
  LET m == IF old THEN b.mark ELSE mark
      far == CASE Rule = "ahead" /\ ~old -> Max(m, b.last)
               [] Rule = "ahead" /\ old /\ ~Off("since-backup") -> Max(Max(m, b.last), Gap * (1 + now))
               [] OTHER -> Max(m, b.last) + Gap * (1 + now - b.at)
      believed == ok /\ (live # {} \/ Off("each-record"))
      n == CASE b.live = {} -> 0
             [] b.live # {} /\ Rule = "none" -> b.last
             [] b.live # {} /\ Rule # "none" /\ believed -> Max(last, b.last)
             [] b.live # {} /\ Rule = "gap" /\ ~believed -> b.last + Gap
             [] b.live # {} /\ Rule \in {"ahead", "days"} /\ ~believed -> far
      top == IF ok /\ ~old THEN Max(Max(m, last), n) ELSE far IN
  /\ MayStart /\ restores < MaxRestores /\ restores' = restores + 1 /\ (old => Stale)
  /\ (b.place # place => old)
  /\ going' = going \cup {[no |-> restores, live |-> b.live, last |-> n, mark |-> top, at |-> "read", signed |-> ok, moved |-> old]}
  \* Going back takes time: a later restore from the same copy starts further on.
  /\ IF old /\ ~Off("same-time") THEN now < MaxNow /\ now' = now + 1 /\ today' = 0 ELSE UNCHANGED <<now, today>>
  /\ UNCHANGED <<live, last, backups, mark, held, made, ok, place>>

Move(g, to) == going' = (going \ {g}) \cup {[g EXCEPT !.at = to]}

WriteMark == \E g \in going :
  /\ g.at = "read" /\ ~Off("mark-first") /\ mark' = (IF g.moved THEN g.mark ELSE Max(mark, g.mark)) /\ Move(g, "noted")
  /\ place' = (IF g.moved THEN place + 1 ELSE place)
  /\ UNCHANGED <<live, last, backups, held, made, now, today, restores, ok>>

WriteBack == \E g \in going :
  /\ g.at = (IF Off("mark-first") THEN "read" ELSE "noted")
  /\ live' = g.live /\ last' = g.last /\ ok' = TRUE
  /\ IF Off("mark-first") THEN Move(g, "back") ELSE going' = going \ {g}
  /\ UNCHANGED <<backups, mark, held, made, now, today, restores, place>>

MarkAfter == \E g \in going :
  /\ g.at = "back" /\ mark' = Max(mark, g.mark) /\ going' = going \ {g}
  /\ UNCHANGED <<live, last, backups, held, made, now, today, restores, ok, place>>

\* The process ends here, with or without the machine.
Stop == \E g \in going : going' = going \ {g} /\ UNCHANGED <<live, last, backups, mark, held, made, now, today, restores, ok, place>>

Next ==
  \/ Revise \/ Extend \/ NextDay \/ Backup \/ Break \/ WriteMark \/ WriteBack \/ MarkAfter \/ Stop
  \/ \E b \in backups, o \in BOOLEAN : Read(b, o)
Spec == Init /\ [][Next]_vars

-----------------------------------------------------------------------------
\* What someone outside gets for a reference it holds: the same content, or
\* nothing ("lost").  Never the content of another version.
WMH36_NeverOtherContent == \A h \in held : \A v \in live : v[1] = h[1] => v[2] = h[2]
\* While the record is there, a number that was used is known as used, so it is
\* answered with "lost" and not with "there is no such version".
WMH36_LostIsKnown == live # {} => \A h \in held : h[1] <= last

\* It must be possible to lose a version, and to go on after that; and to bring
\* back a record that an older backup did not hold.
Never_LostThenRevised == ~(\E h \in held : h \notin live /\ \E v \in live : v[1] > h[1])
Never_BroughtBack == ~(ok /\ made > 0 /\ live = {} /\ \E g \in going : g.live # {})
=============================================================================
