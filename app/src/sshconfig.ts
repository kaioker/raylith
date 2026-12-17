import * as monaco from 'monaco-editor';

/**
 * Syntax colors for ssh config files (~/.ssh/config and its Includes), so a
 * host block reads at a glance the way it does in VS Code:
 *   Host / Match          the block opener, bold
 *   the host patterns     bold, wildcards and ! set apart
 *   directives            HostName, User, IdentityFile, ...
 *   values                paths, numbers, yes/no, %h-style tokens, quotes
 *   comments              # to the end of the line
 */
export const SSH_CONFIG = 'ssh-config';

// Every token ends the value part of a line when it reaches the end of it.
const end = (token: string) => ({ cases: { '@eos': { token, next: '@pop' }, '@default': token } });

const value: monaco.languages.IMonarchLanguageRule[] = [
  [/#.*$/, { token: 'comment', next: '@pop' }],
  [/"(?:[^"\\]|\\.)*"/, end('string')],
  [/%[%a-zA-Z]|\$\{[A-Za-z_]\w*\}/, end('variable')],
  [/\b(?:yes|no|ask|confirm|auto|autoask|none|any|inet6?|force|accept-new|off|on|always|never)\b/, end('constant')],
  [/\d+(?:\.\d+)*\b/, end('number')],
  [/[~/][^\s#"%]*/, end('string')],
  [/[!*?,=]/, end('operator')],
  [/[^\s#"%!*?,=~/]+/, end('value')],
  [/\s+/, end('white')],
];

let done = false;

export function registerSshConfig() {
  if (done) return;
  done = true;
  monaco.languages.register({ id: SSH_CONFIG, aliases: ['SSH Config'], filenames: ['ssh_config', 'sshd_config'] });
  monaco.languages.setLanguageConfiguration(SSH_CONFIG, {
    comments: { lineComment: '#' },
    brackets: [],
    autoClosingPairs: [{ open: '"', close: '"' }],
  });
  monaco.languages.setMonarchTokensProvider(SSH_CONFIG, {
    ignoreCase: true,
    tokenizer: {
      root: [
        [/^\s*#.*$/, 'comment'],
        [/^(\s*)(Host)\b(\s*=?\s*)/, ['white', 'keyword.block', { cases: { '@eos': 'white', '@default': { token: 'white', next: '@hosts' } } }]],
        [/^(\s*)(Match)\b(\s*=?\s*)/, ['white', 'keyword.block', { cases: { '@eos': 'white', '@default': { token: 'white', next: '@match' } } }]],
        [/^(\s*)([A-Za-z][A-Za-z0-9]*)(\s*=?\s*)/, ['white', 'attribute', { cases: { '@eos': 'white', '@default': { token: 'white', next: '@value' } } }]],
        [/.+$/, 'invalid'],
      ],
      hosts: [
        [/#.*$/, { token: 'comment', next: '@pop' }],
        [/!/, end('operator')],
        [/[*?]/, end('host.wildcard')],
        [/[^\s#!*?]+/, end('host.pattern')],
        [/\s+/, end('white')],
      ],
      match: [
        [/\b(?:all|canonical|final|exec|localnetwork|host|originalhost|tagged|user|localuser)\b/, end('keyword')],
        ...value,
      ],
      value,
    },
  });
}

/** True if a file with no known language reads like an ssh config. */
export function looksLikeSshConfig(path: string, content: string): boolean {
  const name = path.slice(path.lastIndexOf('/') + 1).toLowerCase();
  const sshy = name === 'config' || path.includes('ssh') || path.includes('config.d/');
  return sshy && /^\s*(?:#\s*)?(?:Host|Match|Include|IdentityFile|HostName)\b/im.test(content);
}
