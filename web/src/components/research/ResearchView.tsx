import { useCallback, useEffect, useRef, useState } from "react";
import {
  createNote,
  deleteNote,
  listNotes,
  updateNote,
  type Note,
  type NoteKind,
} from "../../api";

const TITLES: Record<NoteKind, string> = { strategy: "Strategies", library: "Library" };
const AUTOSAVE_MS = 600;

type SaveStatus = "" | "Saving…" | "Saved" | "Error";

// Master/detail notes editor backing the Research → Strategies / Library tabs.
// List on the left, debounced-autosave editor on the right. Styles live in
// theme.css (.research-view / .rs-*).
export default function ResearchView({ kind }: { kind: NoteKind }) {
  const [notes, setNotes] = useState<Note[]>([]);
  const [selectedId, setSelectedId] = useState<number | null>(null);
  const [title, setTitle] = useState("");
  const [body, setBody] = useState("");
  const [status, setStatus] = useState<SaveStatus>("");
  const saveTimer = useRef<ReturnType<typeof setTimeout> | null>(null);

  const selectNote = useCallback((note: Note) => {
    setSelectedId(note.id);
    setTitle(note.title);
    setBody(note.body);
    setStatus("");
  }, []);

  // (Re)load whenever the tab switches between Strategies and Library.
  useEffect(() => {
    let active = true;
    listNotes(kind)
      .then((rows) => {
        if (!active) return;
        setNotes(rows);
        if (rows.length) selectNote(rows[0]);
        else {
          setSelectedId(null);
          setTitle("");
          setBody("");
        }
      })
      .catch(() => active && setStatus("Error"));
    return () => {
      active = false;
    };
  }, [kind, selectNote]);

  const persist = useCallback(
    async (id: number, nextTitle: string, nextBody: string) => {
      setStatus("Saving…");
      try {
        const saved = await updateNote(id, nextTitle, nextBody);
        setNotes((ns) => ns.map((n) => (n.id === id ? saved : n)));
        setStatus("Saved");
      } catch {
        setStatus("Error");
      }
    },
    [],
  );

  // Debounce edits into a single save so typing stays responsive.
  const scheduleSave = useCallback(
    (nextTitle: string, nextBody: string) => {
      if (selectedId == null) return;
      if (saveTimer.current) clearTimeout(saveTimer.current);
      saveTimer.current = setTimeout(() => persist(selectedId, nextTitle, nextBody), AUTOSAVE_MS);
    },
    [selectedId, persist],
  );

  const onTitle = (v: string) => {
    setTitle(v);
    scheduleSave(v, body);
  };
  const onBody = (v: string) => {
    setBody(v);
    scheduleSave(title, v);
  };

  const onNew = async () => {
    try {
      const note = await createNote(kind, "Untitled", "");
      setNotes((ns) => [note, ...ns]);
      selectNote(note);
    } catch {
      setStatus("Error");
    }
  };

  const onDelete = async () => {
    if (selectedId == null) return;
    const id = selectedId;
    try {
      await deleteNote(id);
      setNotes((ns) => {
        const rest = ns.filter((n) => n.id !== id);
        if (rest.length) selectNote(rest[0]);
        else {
          setSelectedId(null);
          setTitle("");
          setBody("");
        }
        return rest;
      });
    } catch {
      setStatus("Error");
    }
  };

  const fmtDate = (iso: string) => {
    const d = new Date(iso);
    return Number.isNaN(d.getTime()) ? "" : d.toLocaleDateString();
  };

  return (
    <div className="research-view">
      <div className="rs-list">
        <div className="rs-list-head">
          <span className="panel-title-text">{TITLES[kind]}</span>
          <button className="rs-new" onClick={onNew}>
            + New
          </button>
        </div>
        <div className="rs-rows">
          {notes.map((n) => (
            <div
              key={n.id}
              className={`rs-row${n.id === selectedId ? " sel" : ""}`}
              onClick={() => selectNote(n)}
            >
              <span className="rs-title">{n.title || "Untitled"}</span>
              <span className="rs-date">{fmtDate(n.updated_at)}</span>
            </div>
          ))}
        </div>
      </div>
      <div className="rs-editor">
        {selectedId == null ? (
          <div className="empty">No notes yet — “+ New” to start one.</div>
        ) : (
          <>
            <div className="rs-editor-bar">
              <input
                className="rs-title-input"
                value={title}
                onChange={(e) => onTitle(e.target.value)}
                placeholder="Title"
              />
              <span className="rs-status">{status}</span>
              <button className="rs-del" onClick={onDelete}>
                Delete
              </button>
            </div>
            <textarea
              className="rs-body"
              value={body}
              onChange={(e) => onBody(e.target.value)}
              placeholder="Write your note…"
            />
          </>
        )}
      </div>
    </div>
  );
}
