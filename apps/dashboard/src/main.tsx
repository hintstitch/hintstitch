import { PluginConsent } from "./plugin-consent";
import { StrictMode, useState } from "react";
import { createRoot } from "react-dom/client";
import {
  QueryClient,
  QueryClientProvider,
  useMutation,
  useQuery,
  useQueryClient,
} from "@tanstack/react-query";
import { Inbox, Layers, Users, LogOut } from "lucide-react";
import { Button } from "@/components/ui/button";
import { Login } from "./login";
import { ProjectSettings, Members } from "./settings";
import { Reports } from "./reports";
import { Brand, ErrorLine } from "./forms";
import { api, useResource, HttpError, type User, type Project } from "./data";
import "./app.css";

const client = new QueryClient();
function Workspace({ user }: { user: User }) {
  const cache = useQueryClient(),
    list = useResource<Project[]>("projects", true, true),
    [page, setPage] = useState("Inbox"),
    [picked, setPicked] = useState("");
  const projects = list.data ?? [],
    selectedProject = projects.find((p) => p.id === picked) ?? projects[0],
    project = selectedProject?.id ?? "";
  const signOut = useMutation({
    mutationFn: () => api("sessions", "DELETE"),
    onSuccess: () => {
      cache.removeQueries({ predicate: (q) => q.queryKey[0] !== "sessions" });
      void cache.invalidateQueries({ queryKey: ["sessions"] });
    },
  });
  return (
    <div className="shell">
      <aside className="sidebar">
        <Brand />
        <nav>
          {(user.admin
            ? ([
                ["Inbox", Inbox],
                ["Projects", Layers],
                ["Members", Users],
              ] as const)
            : ([["Inbox", Inbox]] as const)
          ).map(([name, Icon]) => (
            <button
              key={name}
              className={page === name ? "active" : ""}
              onClick={() => setPage(name)}
            >
              <Icon size={18} />
              {name}
            </button>
          ))}
        </nav>
        <label className="project-switch">
          Project
          <select
            aria-label="Current project"
            value={project}
            onChange={(e) => setPicked(e.target.value)}
          >
            {projects.length ? (
              projects.map((p) => (
                <option key={p.id} value={p.id}>{p.name}</option>
              ))
            ) : (
              <option value="">No projects</option>
            )}
          </select>
        </label>
        <footer>
          <span className="avatar team">{user.email[0].toUpperCase()}</span>
          <small>{user.email}</small>
          <button aria-label="Sign out" onClick={() => signOut.mutate()}>
            <LogOut size={16} />
          </button>
        </footer>
      </aside>
      <main className="workspace">
        <header className="title">
          <span>{selectedProject?.name ?? "Workspace"}</span>
          <i>/</i>
          {page === "Inbox" ? "Team inbox" : page}
        </header>
        <ErrorLine error={list.error || signOut.error} />
        {page === "Projects" ? (
          <ProjectSettings
            list={projects}
            project={project}
            onSelected={setPicked}
            onSaved={(id) => {
              setPicked(id);
              void cache.invalidateQueries({ queryKey: ["projects"] });
            }}
          />
        ) : list.isPending ? (
          <p className="empty">Loading projects…</p>
        ) : !project ? (
          <div className="empty">
            <Layers />
            <h2>No projects yet</h2>
            {user.admin && (
              <Button onClick={() => setPage("Projects")}>
                Create a project
              </Button>
            )}
          </div>
        ) : page === "Members" ? (
          <Members key={project} project={project} />
        ) : (
          <Reports key={project} project={project} />
        )}
      </main>
    </div>
  );
}
function App() {
  const user = useQuery({
    queryKey: ["sessions"],
    queryFn: async () => {
      try {
        return await api<User>("sessions");
      } catch (error) {
        if (error instanceof HttpError && error.status === 401) return null;
        throw error;
      }
    },
    retry: false,
  });
  if (user.isPending) return <p className="empty">Loading workspace…</p>;
  if (user.error) return <ErrorLine error={user.error} />;
  if (user.data && location.pathname === "/oauth/authorize")
    return <PluginConsent email={user.data.email} />;
  return user.data ? <Workspace user={user.data} /> : <Login />;
}
createRoot(document.getElementById("root")!).render(
  <StrictMode>
    <QueryClientProvider client={client}>
      <App />
    </QueryClientProvider>
  </StrictMode>,
);
