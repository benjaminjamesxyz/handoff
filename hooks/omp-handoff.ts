// Installed by `handoff wire` as `.omp/hooks/pre/handoff.ts`; removed by `handoff unwire`.
// Forwards three omp events to `handoff hook <event>`:
//   before_agent_start  -> `prompt`   the handoff brief joins the system prompt
//   session_stop         -> `stop`     exit 2 refuses to stop until HANDOFF.md is restamped
//   tool_result (bash)   -> `failure`  a failed command comes with the matching `handoff add fail`
// When `handoff` is missing or fails, every handler stays silent: a hook never breaks a session.
import { execFileSync } from "node:child_process";
import type { ExtensionAPI } from "@oh-my-pi/pi-coding-agent";

type Run = { text: string } | { refused: string };

function run(event: "prompt" | "stop" | "failure", stdin = ""): Run | undefined {
	try {
		const text = execFileSync("handoff", ["hook", event], {
			input: stdin,
			encoding: "utf8",
			timeout: 15_000,
			stdio: ["pipe", "pipe", "pipe"],
		}).trim();
		return text ? { text } : undefined;
	} catch (err) {
		// Node's execFileSync error carries the exit status and whatever the child printed on stderr.
		const failure = typeof err === "object" && err !== null ? err : {};
		const status = "status" in failure ? failure.status : undefined;
		const stderr = "stderr" in failure ? failure.stderr : undefined;
		const refused = status === 2 && typeof stderr === "string" ? stderr.trim() : "";
		return refused ? { refused } : undefined;
	}
}

/** A session is refused this many times even if the gate keeps complaining, so it can always end. */
const REFUSAL_LIMIT = 2;

export default function (pi: ExtensionAPI) {
	let refusals = 0;

	pi.on("session_clear", () => {
		refusals = 0;
	});

	pi.on("before_agent_start", (event) => {
		const result = run("prompt");
		if (!result || !("text" in result)) return;
		// omp may pass a `sections` bag: adding a section keeps the cached system prompt prefix.
		const options = "systemPromptOptions" in event ? event.systemPromptOptions : undefined;
		const sections = options && typeof options === "object" && "sections" in options ? options.sections : undefined;
		if (sections && typeof sections === "object") {
			Object.assign(sections, { handoff: result.text });
			return;
		}
		if (Array.isArray(event.systemPrompt)) return { systemPrompt: [...event.systemPrompt, result.text] };
	});

	pi.on("session_stop", (event) => {
		if (event.stop_hook_active) return;
		const result = run("stop");
		if (!result || !("refused" in result) || ++refusals > REFUSAL_LIMIT) return;
		return { decision: "block" as const, reason: result.refused };
	});

	pi.on("tool_result", (event) => {
		if (event.toolName !== "bash" || !event.isError) return;
		const error = event.content
			.filter((block) => block.type === "text")
			.map((block) => block.text)
			.join("\n");
		const result = run("failure", JSON.stringify({ tool_name: "Bash", tool_input: event.input, error }));
		if (!result || !("text" in result)) return;
		const context: unknown = JSON.parse(result.text).hookSpecificOutput?.additionalContext;
		if (typeof context !== "string" || !context) return;
		return { additionalContext: context };
	});
}
