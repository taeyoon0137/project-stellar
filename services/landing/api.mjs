import { homedir } from 'node:os'
import { delimiter, join } from 'node:path'
import { execFileSync } from 'node:child_process'
import { readdirSync, readFileSync } from 'node:fs'

const root = new URL('../../', import.meta.url)
const read = file => readFileSync(new URL(file, root), 'utf8')
const cargoBin = join(process.env.CARGO_HOME || join(homedir(), '.cargo'), 'bin')
const cargo = (...args) => execFileSync('cargo', ['run', '--locked', '--quiet', ...args],
  { cwd: root, env: { ...process.env, PATH: process.env.PATH + delimiter + cargoBin }, encoding: 'utf8', maxBuffer: 16 * 1024 * 1024 })
const code = value => '`' + value + '`'
const block = (lang, source) => '```' + lang + '\n' + source.trim() + '\n```'
const section = (title, ...lines) => ['## ' + title, ...lines].filter(Boolean).join('\n\n')
const page = (name, intro, entries) => ['# ' + name, intro, ...entries].join('\n\n') + '\n'
const field = p => p.name + (p.optional || p.required === false ? '?' : '') + ': ' + p.type

export function generate() {
  const host = JSON.parse(read('schemas/plugin-host-api.idl.json'))
  const { tools, resources } = JSON.parse(cargo('-p', 'stellar-mcp', '--example', 'site_catalog'))
  const help = cargo('-p', 'stellar-cli', '--bin', 'stellar', '--', '--help')
  const commands = help.split('\n명령:\n')[1].split('\n\n')[0].split('\n')
  const sdk = readdirSync(new URL('sdk/plugin/', root)).filter(file => file.endsWith('.d.ts'))
  const header = read('crates/ffi/include/stellar_ffi.h')
  const functions = [...header.matchAll(/^(\w+\s+(stellar_\w+)\([^;]+\);)/gm)]
  const methods = host.namespaces.flatMap(ns => ns.methods.map(m => ({ ...m, name: ns.name + '.' + m.name })))
  if (![methods, host.types, sdk, tools, resources, commands, functions].every(list => list.length))
    throw new Error('Missing Stellar API definitions')

  function edition(ko) {
    const t = (en, kr) => ko ? kr : en
    const perm = item => t('Permission', '권한') + ' · ' + (item.permission ? code(item.permission) : t('None', '없음'))
    const schema = (label, data) => `<details><summary>${label}</summary>\n\n${block('json', JSON.stringify(data, null, 2))}\n\n</details>`
    const link = (id, name, detail) => `- [${name}](${id}.md) · ${detail}`
    const assignment = item => t('Availability', '실행 환경') + ' · ' + code(item.availability)
    const eventTitle = t('Events', '이벤트')
    const index = page(t('API reference', 'API 레퍼런스'),
      t('Choose how you want to work with a Stellar project.', 'Stellar 프로젝트로 할 일에 맞는 인터페이스를 선택하세요.'), [
        section(t('Build a plugin', '플러그인 개발'), [
          link('host', 'Host API', t('Read a document, send commands and listen for changes.', '문서를 읽고 명령을 보내거나 변경 알림을 받습니다.')),
          link('types', t('Data types', '데이터 타입'), t('Look up fields in requests and responses.', '요청과 응답에 쓰이는 필드를 확인합니다.')),
          link('sdk', 'TypeScript SDK', t('Find client, collaboration and WebAssembly declarations.', '클라이언트, 협업, WebAssembly 선언을 확인합니다.')),
        ].join('\n')),
        section(t('Connect an agent', '에이전트 연결'), [
          link('tools', t('MCP tools', 'MCP 도구'), t('Check inputs, grants and execution modes.', '도구별 입력과 권한, 실행 환경을 확인합니다.')),
          link('resources', t('MCP resources', 'MCP 리소스'), t('Find resource addresses and response schemas.', '리소스 주소와 응답 스키마를 확인합니다.')),
        ].join('\n')),
        section(t('Use Stellar outside the editor', '편집기 외부에서 사용'), [
          link('cli', 'CLI', t('Run commands from a terminal or script.', '터미널이나 스크립트에서 명령을 실행합니다.')),
          link('ffi', 'C API', t('Call the Rust core from a native shell.', '네이티브 셸에서 Rust 코어를 호출합니다.')),
        ].join('\n')),
      ])
    return {
      index,
      host: page('Host API', t('RPC methods and events for plugins. Optional fields end in a question mark.', '플러그인용 RPC 메서드와 이벤트입니다. 물음표는 선택 필드를 뜻합니다.'), [
        ...methods.map(m => section(m.name, ko && m.description, perm(m),
          block('text', m.name + '(' + (m.params.length ? '{ ' + m.params.map(field).join(', ') + ' }' : '{}') + ') → ' + m.result),
          host.types.some(type => type.name === m.result) && `[${m.result}](types.md#${m.result.toLowerCase()})`)),
        section(eventTitle, ...host.events.map(e => `### ${e.name}\n\n${ko ? e.description + '\n\n' : ''}${perm(e)} · ${e.min_interval_ms} ms · [${e.payload}](types.md#${e.payload.toLowerCase()})`)),
      ]),
      types: page(t('Data types', '데이터 타입'), t('Field names and wire types from the plugin IDL. Optional fields end in a question mark.', '플러그인 IDL에 정의된 필드 이름과 전송 타입입니다. 물음표는 선택 필드를 뜻합니다.'),
        host.types.map(type => section(type.name, block('text', type.fields.map(field).join('\n'))))),
      sdk: page('TypeScript SDK', t('These declarations describe the modules in sdk/plugin. Import the corresponding .js file in a plugin WebView.', 'sdk/plugin의 모듈 선언입니다. 플러그인 WebView에서 이름이 같은 .js 파일을 가져오세요.'),
        sdk.map(file => section(file, block('typescript', read('sdk/plugin/' + file))))),
      tools: page(t('MCP tools', 'MCP 도구'), t('Each tool lists its grant, availability and input schema. Access also depends on the active session.', '도구별 권한과 실행 환경, 입력 스키마입니다. 세션에 따라 사용할 수 있는 도구가 다릅니다.'),
        tools.map(m => section(m.name, ko ? m.description : m.title, [assignment(m), t('Grant', '권한'), code(m.grant),
          m.enabledByDefault ? t('Enabled by default', '기본 활성화') : t('Disabled by default', '기본 비활성화')].join(' · '),
          t('Required inputs', '필수 입력') + ' · ' + (m.inputSchema.required?.map(code).join(', ') || t('None', '없음')),
          schema(t('Input schema', '입력 스키마'), m.inputSchema)))),
      resources: page(t('MCP resources', 'MCP 리소스'), t('Read project data using a resource URI or URI template.', '리소스 URI 또는 URI 템플릿으로 프로젝트 데이터를 읽습니다.'),
        resources.map(r => section(r.name, ko ? r.description : r.title, code(r.uri ?? r.uriTemplate),
          assignment(r) + (r.paginated ? t(' · Paginated', ' · 페이지 단위') : ''), schema(t('Response schema', '응답 스키마'), r.contentSchema)))),
      cli: page('CLI', t('The command summaries below come directly from stellar --help, which is in Korean.', 'stellar --help에서 가져온 명령별 사용법입니다.'),
        [...commands.map(line => {
          const [, command, summary] = line.match(/^ +(\S+)\s+(.+)$/)
          return section('stellar ' + command, block('text', summary))
        }), section(t('Query targets and exit codes', '조회 대상과 종료 코드'), block('text', help.slice(help.indexOf('query 대상:'))))]),
      ffi: page('C API', t('Function signatures from stellar_ffi.h. Check the returned status before using output parameters.', 'stellar_ffi.h의 함수 선언입니다. 출력 인자를 사용하기 전에 반환 상태를 확인하세요.'),
        [section(t('Status codes', '상태 코드'), block('c', header.match(/typedef enum StellarStatus[^}]+} StellarStatus;/)[0])),
          ...functions.map(match => {
            const [, signature, name] = match
            const comment = header.slice(0, match.index).trimEnd().split('/*').at(-1)
            const note = comment.endsWith('*/') ? comment.slice(0, -2).replace(/\n \* ?/g, ' ').trim() : ''
            return section(name, ko && note.replaceAll('<', '&lt;'), block('c', signature))
          })]),
    }
  }
  return { en: edition(false), ko: edition(true) }
}
