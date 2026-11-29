// Run with `bun test tests/omp_hook.test.ts`: drives the omp hook with a fake omp and a fake `handoff`.
import { afterAll, beforeAll, expect, test } from "bun:test";
import { chmodSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import hook from "../hooks/omp-handoff.ts";

const dir = mkdtempSync(join(tmpdir(), "handoff-hook-"));
type Handler = (event: unknown) => unknown;
const handlers: Record<string, Handler> = {};

beforeAll(() => {
	const script = join(dir, "handoff");
	writeFileSync(
		script,
		[
			"#!/bin/sh",
			'case "$2" in',
			'\tprompt) echo "[handoff] brief" ;;',
			'\tstop) echo "HANDOFF.md is behind the work" >&2; exit 2 ;;',
			'\tfailure) echo \'{"hookSpecificOutput":{"additionalContext":"record it: handoff add fail \\"x\\" --why \\"y\\""}}\' ;;',
			"esac",
			"",
		].join("\n"),
	);
	chmodSync(script, 0o755);
	process.env.PATH = `${dir}:${process.env.PATH}`;
	hook({ on: (name: string, handler: Handler) => (handlers[name] = handler) } as never);
});

afterAll(() => rmSync(dir, { recursive: true }));

const prompt = { type: "before_agent_start", reason: "prompt", prompt: "", systemPrompt: ["base"] };
const stop = { stop_hook_active: false };
const refusal = { decision: "block", reason: "HANDOFF.md is behind the work" };

test("the brief joins the system prompt before each prompt", () => {
	expect(handlers.before_agent_start(prompt)).toEqual({
		systemPrompt: ["base", "[handoff] brief"],
	});
	const sections: Record<string, string> = {};
	handlers.before_agent_start({ ...prompt, systemPromptOptions: { sections } });
	expect(sections.handoff).toBe("[handoff] brief");
});

test("a stale handoff refuses to stop, but never forever", () => {
	expect(handlers.session_stop(stop)).toEqual(refusal);
	expect(handlers.session_stop({ stop_hook_active: true })).toBeUndefined();
	handlers.session_stop(stop);
	expect(handlers.session_stop(stop)).toBeUndefined();
	handlers.session_clear({});
	expect(handlers.session_stop(stop)).toEqual(refusal);
});

test("a failed bash command comes back with the matching handoff add", () => {
	const failed = {
		toolName: "bash",
		isError: true,
		input: { command: "cargo test" },
		content: [{ type: "text", text: "error: boom" }],
	};
	expect(handlers.tool_result(failed)).toEqual({
		additionalContext: 'record it: handoff add fail "x" --why "y"',
	});
	expect(handlers.tool_result({ ...failed, isError: false })).toBeUndefined();
	expect(handlers.tool_result({ ...failed, toolName: "edit" })).toBeUndefined();
});
