import { cleanup } from "@testing-library/svelte";
import { afterEach } from "vitest";
import { TextDecoder, TextEncoder } from "node:util";

Object.assign(globalThis, { TextDecoder, TextEncoder });
afterEach(() => cleanup());
