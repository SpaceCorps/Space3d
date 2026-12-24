// Runs a C# game on the prebuilt engine: two WebAssembly modules with a memory each, and this
// file between them. The engine calls `begin` and `tick`; C# calls `call`.
import * as wire from "./wire.g.js";

/**
 * Load the engine and .NET side by side.
 * `engine` is the module `engine.js`, `dotnet` the export of `_framework/dotnet.js`.
 * `onError(text, over)`: the game stopped. When `over` is true a new game needs a new page.
 * `onProblem(text)`: something is wrong, and the game plays on.
 */
export async function load({ engine, dotnet, onError, onProblem }) {
  const marks = {};
  const mark = (name) => { marks[name] ??= performance.now(); };

  let ours, theirs, inEngine, inRules, rules, memory;
  let measured = null; // see `measure`
  let engineOver = false, lines = {};

  /** C# writes `[method+place]` behind a call, both as hexadecimal numbers: put its file and line there. */
  const placed = (text) => text.replace(/ \[([0-9a-f]+)\+([0-9a-f]+)\]/g, (_, method, at) => {
    const [file, starts] = lines[method] ?? [];
    const line = starts?.findLast(([start]) => start <= parseInt(at, 16))?.[1];
    return line ? ` in ${file}:line ${line}` : "";
  });

  const engineBytes = () => new Uint8Array(memory.buffer);

  /** Copy what the engine wrote to C#. Views are made anew: a memory that grows leaves old ones empty. */
  const there = () => {
    const from = new DataView(memory.buffer).getUint32(inEngine + wire.HEADER_ROWS_USED, true);
    const length = wire.ROWS_AT + from * wire.ROW_SIZE;
    ours.localHeapViewU8().set(new Uint8Array(memory.buffer, inEngine, length), inRules);
  };

  /** Copy what C# wrote to the engine. */
  const back = (rows) => {
    const bytes = ours.localHeapViewU8();
    const word = (at) => new DataView(bytes.buffer).getUint32(inRules + wire.OUT_AT + at, true);
    const to = engineBytes();
    const copy = (at, length) => to.set(bytes.subarray(inRules + at, inRules + at + length), inEngine + at);
    copy(wire.OUT_AT, wire.OUT_SIZE + word(wire.OUT_COMMANDS_USED));
    if (rows && word(wire.OUT_ROWS_CHANGED)) copy(wire.ROWS_AT, word(wire.OUT_ROWS_USED) * wire.ROW_SIZE);
  };

  const finish = (code) => {
    if (code === 0) return 0;
    onError(placed(rules.Error()), engineOver);
    return code;
  };

  /** An exception that not even C# could catch: too many calls inside each other, or .NET has ended. */
  const crashed = (err) => {
    // Mono ends the whole of .NET when its stack is full; nothing else that a game may use can end it.
    const ended = err?.name === "ExitStatus";
    let where = "", over = engineOver || ended;
    try { where = rules.Where(); } catch { over = true; }
    const what = ended || err instanceof RangeError ? "The calls go too deep: most likely a method calls itself without end."
      : over ? "The game broke .NET, for example by writing outside of an array. The page has to be loaded again."
      : "The game stopped in a way that C# cannot tell.";
    onError([what, where && `in ${where}`, String(err?.stack ?? err?.message ?? err)].filter(Boolean).join("\n"), over);
    return 3;
  };

  const begin = () => {
    try {
      there();
      const code = rules.Start();
      if (code === 0) back(true);
      return finish(code);
    } catch (err) { return crashed(err); }
  };

  const tick = () => {
    if (measured) return measured();
    try {
      there();
      const code = rules.Tick();
      if (code === 0) back(true);
      mark("tick");
      return finish(code);
    } catch (err) { return crashed(err); }
  };

  /** A direct call from C#: it comes in the middle of `Tick`, and the engine is entered a second time. */
  const call = (op, length) => {
    if (op === wire.FLUSH) back(false);
    else {
      const bytes = ours.localHeapViewU8();
      engineBytes().set(bytes.subarray(inRules + wire.CALL_AT, inRules + wire.CALL_AT + length), inEngine + wire.CALL_AT);
    }
    let answer;
    try { answer = engine.call(op, length); } catch (err) { engineOver = true; throw err; }
    const size = answer === -0x80000000 ? 0 : Math.abs(answer);
    if (size) ours.localHeapViewU8().set(new Uint8Array(memory.buffer, inEngine + wire.CALL_AT, size), inRules + wire.CALL_AT);
    return answer;
  };

  const engineReady = (async () => {
    ({ memory } = await engine.default());
    theirs = engine.start({ call: begin }, { call: tick }, { call: (_, text) => onProblem(text) });
    inEngine = theirs[0];
    mark("engine");
  })();
  const rulesReady = (async () => {
    // Debugging off, or the interpreter does not optimise.
    ours = await dotnet.withDebugging(0).create();
    ours.setModuleImports("space3d", { call });
    rules = (await ours.getAssemblyExports("Space3d.Browser")).Space3d.Browser.Shell;
    inRules = rules.Address();
    mark("dotnet");
  })();
  await Promise.all([engineReady, rulesReady]);

  const hashes = { engine: engine.hash(), "Space3d.dll": rules.Hash(), "loader.js": wire.HASH };
  if (new Set(Object.values(hashes)).size > 1) {
    const list = Object.entries(hashes).map(([name, hash]) => `${name} has ${hash}`).join(", ");
    throw new Error(`The parts of this game are not from the same build, so it does not start (${list}).`);
  }

  return {
    marks, rules, wire,
    /** Give the engine a file of the game. */
    file: (path, bytes) => engine.file(path, bytes),
    /** Start the game in this dll; what ran before is cleared away. `itsLines` is what the compile service wrote beside it. */
    play(dll, seed = 1, itsLines = {}) {
      lines = itsLines;
      const error = rules.Load(dll, seed);
      if (error) throw new Error(error);
      delete marks.tick;
      engine.begin();
    },
    /** The engine's numbers, see `Counts` in space3d-dotnet-wire. */
    numbers() {
      const values = new Float64Array(memory.buffer, theirs[1], wire.COUNTS.length);
      return Object.fromEntries(wire.COUNTS.map((name, i) => [name, values[i]]));
    },
    /** What C# sees of the things: place and speed of each living one, by slot. */
    things() {
      const view = new DataView(ours.localHeapViewU8().buffer, inRules);
      const three = (at) => [0, 4, 8].map((i) => view.getFloat32(at + i, true));
      const found = {};
      for (let slot = 0; slot < view.getUint32(wire.OUT_AT + wire.OUT_ROWS_USED, true); slot++) {
        const row = wire.ROWS_AT + slot * wire.ROW_SIZE;
        if (view.getUint32(row + wire.ROW_FLAGS, true)) found[slot] = { at: three(row), speed: three(row + wire.ROW_VELOCITY) };
      }
      return found;
    },
    memory: () => ({ engine: memory.buffer.byteLength, dotnet: ours.localHeapViewU8().buffer.byteLength }),
    /** Copy to C# or back `count` times, for measuring. */
    copies(rows, count) {
      const bytes = wire.ROWS_AT + rows * wire.ROW_SIZE;
      const start = performance.now();
      for (let i = 0; i < count; i++) ours.localHeapViewU8().set(new Uint8Array(memory.buffer, inEngine, bytes), inRules);
      return (performance.now() - start) / count;
    },
    /**
     * Note the parts of every tick in milliseconds: `there`, `rules`, `back`, whether the collector ran,
     * and the engine's `pack`, `commands` and `rows` of the tick before. Undefined ends it.
     */
    measure(note) {
      measured = note && (() => {
        const before = [rules.Collections(0), rules.Collections(1)];
        const engineTimes = new Float64Array(memory.buffer, theirs[1], 6).slice();
        const a = performance.now();
        there();
        const b = performance.now();
        const code = rules.Tick();
        const c = performance.now();
        if (code === 0) back(true);
        const d = performance.now();
        const [, pack, , commands, rows, frame] = engineTimes;
        note({ at: a, there: b - a, rules: c - b, back: d - c, pack, commands, rows, frame,
          young: rules.Collections(0) - before[0], all: rules.Collections(1) - before[1] });
        return finish(code);
      });
    },
  };
}
