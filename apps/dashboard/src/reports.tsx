import { attachmentTypes, attachmentHint, selectionError } from "./attachments";
import { useState } from "react";
import { useMutation, useQueryClient } from "@tanstack/react-query";
import {
  Inbox,
  ArrowLeft,
  ArrowUpRight,
  Send,
  MessageSquare,
  Image as ImageIcon,
  CornerDownRight,
} from "lucide-react";
import { Button } from "@/components/ui/button";
import { Textarea } from "@/components/ui/textarea";
import { Badge } from "@/components/ui/badge";
import { api, useResource, date, type Report, type Thread } from "./data";
import { ErrorLine, Form } from "./forms";
function BoardPublication({ path, publication, refresh }: {
  path: string; publication: Thread["publication"]; refresh: () => Promise<void>;
}) {
  const [title, setTitle] = useState(publication?.title ?? "");
  const [summary, setSummary] = useState(publication?.summary ?? "");
  const [preview, setPreview] = useState(false);
  return <details>
    <summary>{publication ? "Edit board entry" : "Publish to feedback board"}</summary>
    <Form submit={async () => {
      if (!preview) { setPreview(true); return; }
      await api(path + "/board", "PUT", { title, summary });
      setPreview(false);
      await refresh();
    }}>{busy => <>
      {preview ? <section><h3>{title}</h3><p>{summary}</p>
        <Button type="button" disabled={busy} onClick={() => setPreview(false)}>Edit text</Button>
      </section> : <>
        <label>Board title<input required maxLength={200} value={title} onChange={e => setTitle(e.target.value)} /></label>
        <label>Board summary<Textarea required maxLength={4000} value={summary} onChange={e => setSummary(e.target.value)} /></label>
      </>}
      <Button disabled={busy || !title.trim() || !summary.trim()}>{preview ? "Publish to verified users" : "Preview board entry"}</Button>
    </>}</Form>
    {publication && <Form submit={async () => { await api(path + "/board", "DELETE"); await refresh(); }}>
      {busy => <Button disabled={busy}>Withdraw board entry</Button>}
    </Form>}
  </details>;
}
function Conversation({ path, back }: { path: string; back: () => void }) {
  const thread = useResource<Thread>(path, true, true),
    cache = useQueryClient(),
    [files, setFiles] = useState<File[]>([]),
    [fileError, setFileError] = useState(""),
    [body, setBody] = useState(""),
    [draft, setDraft] = useState(() => crypto.randomUUID());
  const refresh = () => cache.invalidateQueries();
  const change = useMutation({
    mutationFn: (status: string) => api(path, "PATCH", { status }),
    onSuccess: refresh,
  });
  if (thread.error) return <ErrorLine error={thread.error} />;
  if (!thread.data) return <p className="empty">Loading conversation…</p>;
  const { report: r, messages, context } = thread.data;
  return (
    <article className="conversation">
      <Button className="back" variant="ghost" onClick={back}>
        <ArrowLeft />
        Inbox
      </Button>
      <header>
        <div>
          <h2>{r.comment.split("\n")[0] || "Feedback"}</h2>
          <small>
            {r.path || "Feedback"} · {date(r.created)}
          </small>
          {thread.data.source && <p>Build {thread.data.source.build} · {thread.data.source.repository} {thread.data.source.commit ?? "Source unavailable"}</p>}
        </div>
        <select
          aria-label="Report status"
          value={r.status}
          disabled={change.isPending}
          onChange={(e) => change.mutate(e.target.value)}
        >
          {["Open", "In progress", "Resolved"].map((s) => (
            <option key={s}>{s}</option>
          ))}
        </select>
      </header>
      <ErrorLine error={change.error} />
      {thread.data.publication !== undefined && <BoardPublication key={JSON.stringify(thread.data.publication)} path={path} publication={thread.data.publication} refresh={refresh} />}
      {r.image && (
        <figure>
          <figcaption>
            <ImageIcon size={15} /> Viewport capture
            <a
              href={"/team/api/" + path + "/image"}
              target="_blank"
              rel="noreferrer"
              aria-label="Open screenshot"
            >
              <ArrowUpRight size={16} />
            </a>
          </figcaption>
          <img
            src={"/team/api/" + path + "/image"}
            alt="Submitted viewport screenshot"
          />
        </figure>
      )}
      {context && (
        <section aria-label="Capture details">
          <small>
            {context.width} × {context.height} px
          </small>
          <ol>
            {context.elements.map((e, i) => (
              <li key={i}>
                <code>{e.tag}</code> {e.note}
              </li>
            ))}
          </ol>
        </section>
      )}
      {context?.app && (
        <section aria-label="App context" className="app-context">
          <h3>App context</h3>
          <pre>{JSON.stringify(context.app, null, 2)}</pre>
        </section>
      )}
      <div className="timeline">
        {[
          ...(r.comment || thread.data.attachments?.some(f => f.message === null)
            ? [{ id: null, kind: "Visitor", body: r.comment, created: r.created }]
            : []),
          ...messages,
        ].map((m, i) => (
          <section key={i}>
            <span className={"avatar " + (m.kind === "Team" ? "team" : "")}>
              {m.kind[0]}
            </span>
            <div>
              <b>{m.kind}</b>
              <small>{date(m.created)}</small>
              <p>{m.body}</p>
              {thread.data?.attachments?.filter(f => f.message === m.id).map(f => {
                const href = "/team/api/" + path + "/files/" + f.id;
                return <div key={f.id}>
                  {f.mime.startsWith("image/") && <img loading="lazy" width={160} src={href} alt="Attached image" />}
                  <a download href={href}>{f.name}</a> ({f.size} bytes)
                </div>;
              })}
            </div>
          </section>
        ))}
      </div>
      <Form
        submit={async () => {
          let payload: FormData | {body:string; draft:string} = {body, draft};
          if (files.length) {
            payload = new FormData();
            payload.set("body", body);
            payload.set("draft", draft);
            for (const file of files) payload.append("attachments", file);
          }
          await api(path + "/messages", "POST", payload);
          setFiles([]);
          setFileError("");
          setBody("");
          setDraft(crypto.randomUUID());
          await refresh();
        }}
      >
        {(busy) => (
          <div className="composer">
            <label>
              <span>
                <CornerDownRight size={15} /> Reply
              </span>
              <Textarea
                disabled={busy}
                required={!files.length}
                maxLength={16384}
                placeholder="Write a reply…"
                value={body}
                onChange={(e) => setBody(e.target.value)}
              />
            </label>
            {thread.data?.attachments && <div>
              <label>Attach files<input type="file" multiple accept={attachmentTypes} disabled={busy} onChange={e => {
                const next = [...files, ...Array.from(e.target.files ?? [])];
                const error = selectionError(next);
                setFileError(error ?? "");
                if (!error) setFiles(next);
                e.target.value = "";
              }}/></label>
              <small>{attachmentHint}</small>
              {fileError && <p role="alert">{fileError}</p>}
              {files.map((f,i) => <div key={i}>{f.name} ({f.size} bytes) <button type="button" disabled={busy} onClick={() => setFiles(files.filter((_, n) => n !== i))}>Remove</button></div>)}
            </div>}
            <Button disabled={busy || (!files.length && !body.trim())}>
              <Send />
              Send reply
            </Button>
          </div>
        )}
      </Form>
    </article>
  );
}
export function Reports({ project }: { project: string }) {
  const [page, setPage] = useState(0);
  const path = "projects/" + project + "/reports",
    list = useResource<Report[]>(path + "?page=" + page, true, true);
  const [selected, setSelected] = useState(""),
    [mobileDetail, setMobileDetail] = useState(false);
  const items = list.data ?? [],
    id = items.find((r) => r.id === selected)?.id ?? items[0]?.id;
  return (
    <div className={"inbox-layout " + (mobileDetail ? "show-detail" : "")}>
      <section className="report-list">
        <h3>
          Inbox <Badge variant="secondary">{items.length}</Badge>
        </h3>
        <ErrorLine error={list.error} />
        {list.isPending ? (
          <p>Loading reports…</p>
        ) : (
          !items.length && <p>No reports yet.</p>
        )}
        {items.map((r) => (
          <button
            className={"report-row " + (r.id === id ? "selected" : "")}
            key={r.id}
            onClick={() => {
              setSelected(r.id);
              setMobileDetail(true);
            }}
          >
            <b>{r.comment || "Feedback"}</b>
            <small>{date(r.created)}</small>
            <span>
              <MessageSquare size={13} />
              {r.path || "Feedback"} · {r.status}
              {r.finalized && " · Finalized"}
            </span>
          </button>
        ))}
        {(page > 0 || items.length === 50) && (
          <nav aria-label="Inbox pages">
            <Button disabled={page === 0} onClick={() => setPage(page - 1)}>Previous</Button>
            <Button disabled={items.length < 50} onClick={() => setPage(page + 1)}>Next</Button>
          </nav>
        )}
      </section>
      <section className="detail">
        {id ? (
          <Conversation
            key={id}
            path={path + "/" + id}
            back={() => setMobileDetail(false)}
          />
        ) : (
          <div className="empty">
            <Inbox />
            <h2>Your project inbox</h2>
            <p>Submitted feedback will appear here.</p>
          </div>
        )}
      </section>
    </div>
  );
}
