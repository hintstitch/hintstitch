import { useEffect, useRef } from "react";
import { createFeedback, type Options } from "@hintstitch/browser";
import { useFeedback as useReactFeedback } from "@hintstitch/react";

const fixtureProjectId = "16d026d3-cce7-4463-96da-cf7d3c412434";

function useBrowserFeedback(options: Options) {
  const widget = useRef<ReturnType<typeof createFeedback> | null>(null);
  const context = useRef(options.context);
  context.current = options.context;
  const { projectId, serverUrl, identity } = options;
  useEffect(() => {
    const feedback = createFeedback({ projectId, serverUrl, identity, context: () => context.current?.() });
    widget.current = feedback;
    return () => {
      widget.current = null;
      feedback.destroy();
    };
  }, [projectId, serverUrl, identity]);
  return {
    open: (event: { currentTarget: HTMLElement }) => widget.current?.open(event.currentTarget),
  };
}

const params = new URLSearchParams(location.search);
const usePackage = params.get("sdk") === "browser" ? useBrowserFeedback : useReactFeedback;
const signedVisitor = (window as Window & {
  hintstitchTestVisitor?: { email: string; token: string };
}).hintstitchTestVisitor;
const identity = signedVisitor && {
  email: signedVisitor.email,
  getToken: () => Promise.resolve(signedVisitor.token),
};

export function useFeedback(options: Options) {
  return usePackage({
    ...options,
    projectId: params.get("projectId") ?? fixtureProjectId,
    identity,
  });
}
