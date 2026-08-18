/* Shared behaviour for the purview docs: syntax highlighting, theme toggle,
   TOC scroll tracking. Every page loads this; each part no-ops if the page
   does not use it. */

const esc = s => s.replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;');

/* ---- JSON ---- */
function highlightJSON(text){
  return text.split('\n').map(line=>{
    let s = line, res='', last=0, m;
    const re=/("(?:[^"\\]|\\.)*")(\s*:)?|(\/\/.*$)|\b(true|false|null)\b|(-?\d+(?:\.\d+)?)/g;
    while((m=re.exec(s))){
      res += esc(s.slice(last,m.index));
      if(m[3]) res += '<span class="tk-com">'+esc(m[3])+'</span>';
      else if(m[1]){
        if(m[2]!==undefined && m[2]!=='')
          res += '<span class="tk-key">'+esc(m[1])+'</span><span class="tk-punc">'+esc(m[2])+'</span>';
        else res += '<span class="tk-str">'+esc(m[1])+'</span>';
      }
      else if(m[4]) res += '<span class="tk-kw">'+esc(m[4])+'</span>';
      else if(m[5]) res += '<span class="tk-num">'+esc(m[5])+'</span>';
      last = re.lastIndex;
    }
    return res + esc(s.slice(last));
  }).join('\n');
}

/* ---- Rust ---- */
const RUST_KW = new Set(['as','async','await','break','const','continue','crate','dyn','else',
  'enum','extern','false','fn','for','if','impl','in','let','loop','match','mod','move','mut',
  'pub','ref','return','self','Self','static','struct','super','trait','true','type','unsafe',
  'use','where','while']);

function highlightRust(text){
  // Order matters: comments and strings win over everything else.
  const re = /(\/\/[^\n]*)|("(?:[^"\\]|\\.)*")|(#!?\[[^\]]*\])|\b(\d+(?:\.\d+)?)\b|\b([A-Za-z_][A-Za-z0-9_]*)\b/g;
  let out = '', last = 0, m;
  while((m = re.exec(text))){
    out += esc(text.slice(last, m.index));
    if(m[1])      out += '<span class="tk-com">'  + esc(m[1]) + '</span>';
    else if(m[2]) out += '<span class="tk-str">'  + esc(m[2]) + '</span>';
    else if(m[3]) out += '<span class="tk-attr">' + esc(m[3]) + '</span>';
    else if(m[4]) out += '<span class="tk-num">'  + esc(m[4]) + '</span>';
    else {
      const w = m[5];
      if(RUST_KW.has(w))                   out += '<span class="tk-kw">'   + esc(w) + '</span>';
      else if(/^[A-Z]/.test(w))            out += '<span class="tk-type">' + esc(w) + '</span>';
      else if(text[re.lastIndex] === '(')  out += '<span class="tk-fn">'   + esc(w) + '</span>';
      else                                 out += esc(w);
    }
    last = re.lastIndex;
  }
  return out + esc(text.slice(last));
}

/* ---- TOML ---- */
function highlightToml(text){
  return text.split('\n').map(line=>{
    const c = line.match(/^([^#]*)(#.*)$/);
    const body = c ? c[1] : line, comment = c ? c[2] : '';
    const h = esc(body)
      .replace(/^(\s*)(\[[^\]]*\])/, '$1<span class="tk-type">$2</span>')
      .replace(/^(\s*)([A-Za-z0-9_-]+)(\s*=)/, '$1<span class="tk-key">$2</span><span class="tk-punc">$3</span>')
      .replace(/(&quot;[^&]*?&quot;)/g, '<span class="tk-str">$1</span>');
    return h + (comment ? '<span class="tk-com">' + esc(comment) + '</span>' : '');
  }).join('\n');
}

/* ---- Shell ---- */
function highlightShell(text){
  return text.split('\n').map(line=>{
    const c = line.match(/^([^#]*)(#.*)$/);
    const body = c ? c[1] : line, comment = c ? c[2] : '';
    const h = esc(body).replace(/^(\s*)(\S+)/, '$1<span class="tk-fn">$2</span>');
    return h + (comment ? '<span class="tk-com">' + esc(comment) + '</span>' : '');
  }).join('\n');
}

for(const [lang, fn] of Object.entries({
  json: highlightJSON, rust: highlightRust, toml: highlightToml, shell: highlightShell,
})){
  document.querySelectorAll('code.language-' + lang).forEach(el=>{
    el.innerHTML = fn(el.textContent);
  });
}

/* ---- Theme toggle (shared storage key, so all pages agree) ---- */
const root = document.documentElement;
const saved = localStorage.getItem('mgb-theme');
if(saved) root.setAttribute('data-theme', saved);
const btn = document.getElementById('themeBtn');
if(btn){
  btn.addEventListener('click', ()=>{
    const t = root.getAttribute('data-theme') === 'dark' ? 'light' : 'dark';
    root.setAttribute('data-theme', t);
    localStorage.setItem('mgb-theme', t);
  });
}

/* ---- TOC scroll highlighting ---- */
const links = [...document.querySelectorAll('.toc a')];
if(links.length){
  const map = {};
  links.forEach(a=>{ const h = a.getAttribute('href'); if(h && h.startsWith('#')) map[h.slice(1)] = a; });
  const obs = new IntersectionObserver(es=>{
    es.forEach(e=>{ if(e.isIntersecting){
      links.forEach(l=>l.classList.remove('active'));
      if(map[e.target.id]) map[e.target.id].classList.add('active');
    }});
  }, {rootMargin:'-10% 0px -80% 0px', threshold:0});
  document.querySelectorAll('section').forEach(s=>obs.observe(s));
}
