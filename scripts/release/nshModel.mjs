// A small tokenizer for NSIS scripts (`installer-hooks.nsh`), so the installer hooks can be tested by the ORDER and SHAPE
// of their commands instead of by searching source text. It understands exactly what the hooks use: `!macro` / `!macroend`
// (nesting tracked), `!define`, `!include`, `;` and `#` comments, `\` line continuation, "double", 'single' and `back`
// quoted arguments (quotes stripped, `$\"` style escapes kept literal), labels and LogicLib `${If}` style commands.
// It does not evaluate anything.

export class NshParseError extends Error {
  constructor(message, line) {
    super(line ? `${message} (line ${line})` : message);
    this.name = 'NshParseError';
    this.line = line ?? null;
  }
}

const QUOTES = new Set(['"', "'", '`']);

/** Splits one logical line into whitespace separated tokens, honouring quotes and comments. */
function tokenize(text, line) {
  const tokens = [];
  let current = '';
  let started = false;
  let quote = null;
  for (let index = 0; index < text.length; index += 1) {
    const char = text[index];
    if (quote) {
      if (char === '$' && text[index + 1] === '\\' && QUOTES.has(text[index + 2])) {
        current += text.slice(index, index + 3); // NSIS escape for a quote character, not a terminator
        index += 2;
      } else if (char === quote) {
        quote = null;
      } else {
        current += char;
      }
    } else if (QUOTES.has(char) && !started) {
      quote = char;
      started = true;
    } else if ((char === ';' || char === '#') && !started) {
      return tokens;
    } else if (/\s/.test(char)) {
      if (started) {
        tokens.push(current);
        current = '';
        started = false;
      }
    } else {
      current += char;
      started = true;
    }
  }
  if (quote) throw new NshParseError('unterminated quoted argument', line);
  if (started) tokens.push(current);
  return tokens;
}

export function parse(text) {
  const macros = {};
  const defines = {};
  const includes = [];
  const stack = [];

  // Join `\` continuations, remembering the first physical line of each logical line.
  const logical = [];
  let pending = null;
  String(text).replace(/\r\n?/g, '\n').split('\n').forEach((physical, index) => {
    const number = index + 1;
    const trimmedEnd = physical.replace(/\s+$/, '');
    const continued = trimmedEnd.endsWith('\\');
    const piece = continued ? trimmedEnd.slice(0, -1) : physical;
    if (pending) {
      pending.text += ` ${piece.trim()}`;
    } else {
      pending = { text: piece, number };
    }
    if (!continued) {
      logical.push(pending);
      pending = null;
    }
  });
  if (pending) logical.push(pending);

  for (const { text: lineText, number } of logical) {
    const tokens = tokenize(lineText, number);
    if (tokens.length === 0) continue;
    const [first, ...args] = tokens;
    const command = first.toLowerCase();
    if (command === '!macro') {
      if (args.length === 0) throw new NshParseError('!macro needs a name', number);
      const frame = { name: args[0], ops: [], line: number };
      stack.push(frame);
      macros[frame.name] = frame.ops;
      continue;
    }
    if (command === '!macroend') {
      if (stack.length === 0) throw new NshParseError('!macroend without !macro', number);
      stack.pop();
      continue;
    }
    if (command === '!define') {
      if (args.length > 0) defines[args[0]] = args.slice(1).join(' ');
      continue;
    }
    if (command === '!include') {
      if (args.length > 0) includes.push(args[0]);
      continue;
    }
    if (stack.length === 0) continue;
    const ops = stack[stack.length - 1].ops;
    if (tokens.length === 1 && /^[^\s:$]+:$/.test(first)) {
      ops.push({ command: 'label', args: [first.slice(0, -1)], line: number });
    } else {
      ops.push({ command, args, line: number });
    }
  }
  if (stack.length > 0) {
    const open = stack[stack.length - 1];
    throw new NshParseError(`macro ${open.name} is never closed with !macroend`, open.line);
  }
  return { macros, defines, includes };
}
