// folder/ko.json is { "words in the page": "the Korean"  }, with the spaces of a text as one. "name.html": { … } inside it holds what only that page says in another way.
// Words in a page, in the attributes people see or hear, and whole strings in a script are replaced before the page is sent.
export function translate(text, name, both, missing) {
  const words = { ...both, ...both[name] }, has = key => typeof words[key] === 'string'
  const say = part => { const key = part.replace(/\s+/g, ' ').trim(); if (!key) return part; if (has(key)) return part.match(/^\s*/)[0] + words[key] + part.match(/\s*$/)[0]; if (/[A-Za-z]{2}/.test(key.replace(/&\w+;/g, ''))) missing.add(`${name}: ${key}`); return part }
  return text.replace(/<html\b[^>]*>/, tag => /\blang=/.test(tag) ? tag.replace(/\blang="[^"]*"/, 'lang="ko"') : tag.replace('<html', '<html lang="ko"')).split(/(<!--[\s\S]*?-->|<style[\s\S]*?<\/style>|<script[\s\S]*?<\/script>|<[^>]+>)/).map(part => {
    if (part.startsWith('<script')) return part.replace(/(['"`])((?:\\.|(?!\1)[^\\\n])+)\1/g, (all, mark, inner) => has(inner) ? mark + words[inner] + mark : all)
    if (part.startsWith('<!--') || part.startsWith('<style')) return part
    if (part.startsWith('<')) return part.replace(/(\s(?:placeholder|value|data-word|data-text)=")([^"]*)(")/g, (all, before, inner, after) => before + (has(inner) ? words[inner] : inner) + after)
    return say(part)
  }).join('')
}
