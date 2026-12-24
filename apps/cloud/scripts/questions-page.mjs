#!/usr/bin/env node
import { readFileSync, writeFileSync } from "node:fs";
import { fileURLToPath } from "node:url";

const KEYS = ["a", "b", "c", "d"];
export const NEEDS_CONTEXT_NOTE =
	"The contact could not answer this on the page.";
const ASK_ID = /^[0-9A-Za-z_][0-9A-Za-z_-]{0,63}$/;
const BLOCKED =
	/<!--|<\s*\/?\s*(script|iframe|frame|object|embed|base|meta|link|form|plaintext|xmp|textarea|noscript|noembed|noframes|title|style|select|template)\b/i;

const escape = (value) =>
	String(value)
		.replaceAll("&", "&amp;")
		.replaceAll("<", "&lt;")
		.replaceAll(">", "&gt;")
		.replaceAll('"', "&quot;")
		.replaceAll("'", "&#39;");

function text(value, name, limit, optional = false) {
	if (optional && (value === undefined || value === null || value === ""))
		return "";
	if (typeof value !== "string" || !value.trim() || value.length > limit)
		throw new Error(`${name} must be text of 1 to ${limit} characters.`);
	return value.trim();
}

function fragment(value, name) {
	if (value === undefined || value === null || value === "") return "";
	if (typeof value !== "string" || value.length > 200_000)
		throw new Error(
			`${name} must be an HTML string of at most 200,000 characters.`,
		);
	if (BLOCKED.test(value))
		throw new Error(
			`${name} may not contain comments or script, frame, object, embed, base, meta, link, form, plaintext, xmp, textarea, noscript, title, style, select or template tags.`,
		);
	return value;
}

export function validate(spec) {
	if (typeof spec !== "object" || spec === null)
		throw new Error("The spec must be a JSON object.");
	const questions = spec.questions;
	if (
		!Array.isArray(questions) ||
		questions.length < 1 ||
		questions.length > 20
	)
		throw new Error("questions must list 1 to 20 questions.");
	const seen = new Set();
	return {
		title: text(spec.title, "title", 200),
		intro: text(spec.intro, "intro", 4000, true),
		html: fragment(spec.html, "html"),
		questions: questions.map((item, index) => {
			const where = `questions[${index}]`;
			if (typeof item !== "object" || item === null)
				throw new Error(`${where} must be an object.`);
			if (typeof item.askId !== "string" || !ASK_ID.test(item.askId))
				throw new Error(`${where}.askId must be a zm ask id.`);
			if (seen.has(item.askId))
				throw new Error(`${where}.askId appears twice.`);
			seen.add(item.askId);
			if (
				!Array.isArray(item.choices) ||
				item.choices.length < 2 ||
				item.choices.length > 4
			)
				throw new Error(`${where}.choices must list 2 to 4 choices.`);
			const keys = new Set();
			const choices = item.choices.map((choice, position) => {
				const key = choice?.key ?? KEYS[position];
				if (!KEYS.includes(key) || keys.has(key))
					throw new Error(
						`${where}.choices keys must be distinct, from a to d.`,
					);
				keys.add(key);
				return {
					key,
					label: text(
						choice?.label,
						`${where}.choices[${position}].label`,
						400,
					),
				};
			});
			const recommended = item.recommended ?? item.recommend ?? "";
			if (recommended && !keys.has(recommended))
				throw new Error(`${where}.recommended must be one of its choice keys.`);
			if (item.allowText !== undefined && typeof item.allowText !== "boolean")
				throw new Error(`${where}.allowText must be true or false.`);
			return {
				askId: item.askId,
				question: text(item.question, `${where}.question`, 2000),
				choices,
				recommended,
				allowText: item.allowText ?? true,
				html: fragment(item.html, `${where}.html`),
			};
		}),
	};
}

export function binding(spec) {
	return validate(spec).questions.map((question) => ({
		askId: question.askId,
		choices: question.choices.map((choice) => choice.key),
		allowText: question.allowText,
	}));
}

const STYLE = `*{box-sizing:border-box}
body{margin:0;font:17px/1.45 -apple-system,BlinkMacSystemFont,"Segoe UI",Roboto,sans-serif;color:#1d1d1f;background:#f5f5f7}
main{max-width:720px;margin:0 auto;padding:20px 16px 48px}
h1{font-size:1.5em;line-height:1.2;margin:8px 0 12px}
.intro{white-space:pre-wrap;margin:0 0 16px}
.notice{background:#fff4e5;border:1px solid #f0b45a;border-radius:10px;padding:12px;margin:0 0 16px}
.notice[hidden]{display:none}
section.q{background:#fff;border-radius:14px;padding:16px;margin:16px 0;box-shadow:0 1px 3px rgba(0,0,0,.08)}
fieldset{border:0;margin:0;padding:0;min-width:0}
legend{font-weight:600;font-size:1.05em;padding:0;margin:0 0 10px;white-space:pre-wrap}
.extra{overflow-x:auto;margin:0 0 12px}
.extra table{border-collapse:collapse;font-size:.92em}
.extra td,.extra th{border:1px solid #d2d2d7;padding:6px 8px;text-align:left;vertical-align:top}
label.choice{display:flex;gap:12px;align-items:flex-start;padding:12px;margin:8px 0;border:1px solid #d2d2d7;border-radius:10px;cursor:pointer;min-height:48px}
label.choice:has(input:checked){border-color:#0071e3;background:#eef6ff}
label.choice input{width:22px;height:22px;margin:1px 0 0;flex:none}
.key{font-weight:600;text-transform:uppercase}
.tag{display:inline-block;font-size:.78em;background:#e8f5e9;color:#1b5e20;border-radius:6px;padding:1px 6px;margin-left:6px}
.cant{color:#515154}
textarea{width:100%;min-height:84px;font:inherit;padding:10px;border:1px solid #d2d2d7;border-radius:10px;margin-top:8px}
.row{display:flex;gap:12px;align-items:center;margin-top:8px;flex-wrap:wrap}
button{font:inherit;padding:10px 16px;border-radius:10px;border:0;background:#0071e3;color:#fff;min-height:44px}
button:disabled{background:#a1a1a6}
.status{font-size:.92em;color:#515154}
.status.saved{color:#1b7f3b;font-weight:600}
.status.error{color:#b00020}
.count{font-size:.85em;color:#86868b}
h2{font-size:1.1em;margin:28px 0 0}
.asked{font-weight:600;white-space:pre-wrap;margin:0 0 8px}
.said{margin:0;font-weight:500}
.note{margin:4px 0 0;white-space:pre-wrap}
p.status{margin:8px 0 0}
#decided{overflow-wrap:anywhere}`;

// One constant script, so the server's per-script hash never depends on the
// questions; everything it needs is read from the markup, or from the space's
// live set when it has one. That set can change under a reader, so a card they
// have something unsent in is never moved, replaced or removed.
const SCRIPT = `(function(){
var token=(/(?:^#|&)answer=([0-9a-f]{64})(?:&|$)/.exec(location.hash)||[])[1];
var endpoint=location.pathname.replace(/\\/page$/,"/answers");
var CANT="I can't answer this";
var list=document.getElementById("questions"),closed=document.getElementById("decided"),lead=document.getElementById("lead"),notice=document.getElementById("notice");
var reads=0,built={};
function all(query,root){return [].slice.call(root.querySelectorAll(query));}
function el(tag,props,kids){var e=document.createElement(tag);Object.keys(props).forEach(function(key){e[key]=props[key];});(kids||[]).forEach(function(kid){e.append(kid);});return e;}
function status(s,text,kind){var line=s.querySelector(".status");line.textContent=text;line.className="status"+(kind?" "+kind:"");}
function box(s){return s.querySelector("textarea");}
function typed(s){return box(s)&&s.dataset.edited?box(s).value.trim():"";}
function unsent(s){return s.dataset.busy||s.dataset.changed||typed(s)||(box(s)&&box(s)===document.activeElement);}
function lock(s,on){all("input,button",s).forEach(function(e){e.disabled=on;});if(box(s)){box(s).readOnly=on&&!!typed(s);box(s).disabled=on&&!typed(s);}}
function call(method,body){return fetch(endpoint,{method:method,credentials:"omit",headers:body?{"Authorization":"Bearer "+token,"Content-Type":"application/json"}:{"Authorization":"Bearer "+token},body:body?JSON.stringify(body):undefined}).then(function(r){return r.json().catch(function(){return{};}).then(function(j){if(!r.ok){var e=new Error(j.error||"Could not save. Try again.");e.status=r.status;throw e;}return j;});});}
function show(s,a){
var picked=s.querySelector("input:checked"),mine=box(s)&&s.dataset.edited&&box(s).value.trim()!==(a.text||"");
var lost=(mine&&typed(s))||(s.dataset.changed&&picked&&picked.value!==a.key);
s.revision=a.revision;if(!lost)delete s.dataset.changed;
all("input",s).forEach(function(input){input.checked=input.value===a.key;});
if(box(s)&&!mine){delete s.dataset.edited;if(box(s).value.trim()!==(a.text||""))box(s).value=a.text||"";}
if(a.recorded){lock(s,true);status(s,lost?"We already received an answer to this. Yours was not saved.":"Saved and received. Thank you.",lost?"error":"saved");}
else if(!mine)status(s,"Saved"+(a.by?" \\u00b7 "+a.by.name:""),"saved");
}
function save(s){
if(s.dataset.busy){s.dataset.again="1";return;}
var picked=s.querySelector("input:checked"),text=box(s)?box(s).value.trim():"";
if(!picked&&!text){status(s,"Pick a choice or write an answer.","error");return;}
var body={askId:s.dataset.ask};if(picked)body.key=picked.value;if(text)body.text=text;
s.dataset.busy=s.dataset.changed="1";status(s,"Saving\\u2026");
call("POST",body).then(function(a){if(s.dataset.again)return;delete s.dataset.changed;if(box(s)&&box(s).value.trim()===text)delete s.dataset.edited;show(s,a);}).catch(function(e){status(s,e.message,"error");if(e.status===409)load();}).finally(function(){delete s.dataset.busy;if(s.dataset.again){delete s.dataset.again;save(s);}});
}
function wire(s){
all("input[type=radio]",s).forEach(function(input){input.addEventListener("change",function(){save(s);});});
if(box(s))box(s).addEventListener("input",function(){s.dataset.edited="1";s.querySelector(".count").textContent=new TextEncoder().encode(box(s).value).length+" / 2000";status(s,"Not saved yet");});
if(s.querySelector("button"))s.querySelector("button").addEventListener("click",function(){save(s);});
return s;
}
function build(q){
var parts=[el("legend",{})];
q.choices.concat({key:"needs_context",label:CANT+(q.allowText?" (say why below)":"")}).forEach(function(choice){
var cant=choice.key==="needs_context";
var words=el("span",{},cant?[choice.label]:[el("span",{className:"key",textContent:choice.key+")"})," "+choice.label]);
if(choice.key===q.recommended)words.append(el("span",{className:"tag",textContent:"Suggested"}));
parts.push(el("label",{className:"choice"+(cant?" cant":"")},[el("input",{type:"radio",name:"q-"+q.askId+"-"+reads,value:choice.key}),words]));
});
var line=el("span",{className:"status"}),row=[line];line.setAttribute("role","status");line.setAttribute("aria-live","polite");
if(q.allowText){var note=el("textarea",{maxLength:2000,placeholder:"Anything to add? (optional)"});note.setAttribute("aria-label","Your answer in your own words");parts.push(note);row=[el("button",{type:"button",textContent:"Save note"}),line,el("span",{className:"count"})];}
var s=el("section",{className:"q"},[el("fieldset",{},parts.concat(el("div",{className:"row"},row)))]);
s.dataset.ask=q.askId;s.question=q.question;
return wire(s);
}
function words(s){return [s.dataset.ask,s.question,!!box(s)].concat(all("label",s).map(function(label){return label.textContent;})).join("\\n");}
function place(questions){
var had=[].slice.call(list.children),old={};
had.forEach(function(s){old[words(s)]=s;});
var cards=questions.map(function(q){var made=build(q),s=old[words(made)]||made;s.closed=false;delete old[words(s)];return s;});
had.forEach(function(s,i){if(old[words(s)]!==s)return;s.closed=true;if(unsent(s))cards.splice(i,0,s);else s.remove();});
if(cards.some(function(s,i){return list.children[i]!==s;})){
var at=cards.findIndex(function(s){return s.contains(document.activeElement);});
cards.forEach(function(s,i){if(i<at)cards[at].before(s);else if(i!==at)list.append(s);});
}
cards.forEach(function(s,i){s.querySelector("legend").textContent=(i+1)+". "+s.question;});
}
function when(at){var day=new Date(at||NaN);return isNaN(day)?"":" on "+day.toLocaleDateString(undefined,{day:"numeric",month:"short",year:"numeric"});}
function follow(set,answers){
var open={},done={},cards=[],waiting=[];
set.questions.forEach(function(q){open[q.askId]=q;});
set.decided.forEach(function(d){done[d.askId]=d;});
var again=function(a,question){return set.questions.concat(set.decided).some(function(x){return x.askId!==a.askId&&x.question===question;});};
var said=function(a){return a.key==="needs_context"?CANT:a.choice||(built[a.askId]&&built[a.askId].labels[a.key])||"";};
var card=function(question,lines){return el("section",{className:"q"},[el("p",{className:"asked",textContent:question})].concat(lines.filter(function(line){return line[1];}).map(function(line){return el("p",{className:line[0],textContent:line[1]});})));};
var early=function(a){var words=[said(a),a.text].filter(Boolean).join(": ");return "We closed this before we received "+(a.by?a.by.name+"\\u2019s":"your")+" answer"+(words?": \\u201c"+words+"\\u201d":".");};
var late={},cant={};
answers.forEach(function(a){
var d=done[a.askId],question=d?d.question:a.question||(built[a.askId]&&built[a.askId].question);
if(open[a.askId]||!question)return;
if(!a.recorded){if(d&&d.by==="you"&&(!a.key||d.answer===said(a))&&(d.note||"")===(a.text||""))return;late[a.askId]=a;if(!d)cards.push(card(question,[["status","This question is closed."],["status",early(a)]]));}
else if(a.key==="needs_context"&&(!d||d.by==="you")&&!again(a,question)){cant[a.askId]=a;waiting.push(card(question,[["said",CANT],["note",a.text],["status",(a.by?a.by.name:"You")+" answered"+when(a.answeredAt)+". Waiting on us."]]));}
});
var decided=set.decided.filter(function(d){return !cant[d.askId];}).map(function(d){return card(d.question,[["said",d.answer],["note",d.by==="you"?d.note:""],["status",(d.by==="you"?"You answered":"Our team answered")+when(d.at)],["status",late[d.askId]?early(late[d.askId]):""]]);}).concat(cards);
place(set.questions);
all("section",list).forEach(function(s){
if(s.dataset.busy)return;
if(s.closed){s.dataset.shut="1";lock(s,true);status(s,(done[s.dataset.ask]?"This was already answered.":open[s.dataset.ask]?"We changed this question.":"This question is closed.")+(typed(s)||s.dataset.changed?" Not saved.":""),"error");}
else if(s.dataset.shut){delete s.dataset.shut;lock(s,false);status(s,typed(s)||s.dataset.changed?"Not saved yet":"");}
});
closed.replaceChildren.apply(closed,waiting.concat(decided.length?[el("h2",{textContent:"Decided"})]:[],decided));
lead.hidden=!set.questions.length&&closed.children.length+list.children.length>0;
lead.textContent=list.children.length?leadText:"No questions right now.";
}
function load(){
var read=++reads;
call("GET").then(function(r){
if(read!==reads)return;
var answers=r.answers||[];
notice.hidden=true;
if(Array.isArray(r.questions)&&Array.isArray(r.decided))follow(r,answers);
answers.forEach(function(a){
var s=all("section",list).filter(function(x){return x.dataset.ask===a.askId&&!x.closed;})[0];
if(s&&!s.dataset.busy&&a.revision>=(s.revision||0)&&(a.recorded||!s.dataset.changed))show(s,a);
});
}).catch(function(e){if(read!==reads)return;notice.textContent=e.message;notice.hidden=false;});
}
var leadText=lead.textContent;
all("section",list).forEach(function(s){
var labels={};
all("label",s).forEach(function(label){var key=label.querySelector(".key");if(key)labels[label.querySelector("input").value]=key.nextSibling.textContent.trim();});
s.question=s.querySelector("legend").textContent.replace(/^\\d+\\. /,"");
built[s.dataset.ask]={question:s.question,labels:labels};
wire(s);
if(!token)lock(s,true);
});
if(!token){notice.hidden=false;return;}
load();
document.addEventListener("visibilitychange",function(){if(!document.hidden)load();});
})();`;

export function render(spec) {
	const page = validate(spec);
	const questions = page.questions
		.map((question, index) => {
			const name = `q${index}`;
			const choices = question.choices
				.map(
					(choice) =>
						`<label class="choice"><input type="radio" name="${name}" value="${choice.key}"><span><span class="key">${choice.key})</span> ${escape(choice.label)}${choice.key === question.recommended ? '<span class="tag">Suggested</span>' : ""}</span></label>`,
				)
				.join("\n");
			const cant = `<label class="choice cant"><input type="radio" name="${name}" value="needs_context"><span>I can't answer this${question.allowText ? " (say why below)" : ""}</span></label>`;
			const box = question.allowText
				? `<textarea maxlength="2000" aria-label="Your answer in your own words" placeholder="Anything to add? (optional)"></textarea>`
				: "";
			const row = `<div class="row">${question.allowText ? '<button type="button">Save note</button>' : ""}<span class="status" role="status" aria-live="polite"></span>${question.allowText ? '<span class="count"></span>' : ""}</div>`;
			return `<section class="q" data-ask="${escape(question.askId)}"><fieldset><legend>${index + 1}. ${escape(question.question)}</legend>
${question.html ? `<div class="extra">${question.html}</div>\n` : ""}${choices}
${cant}
${box}${row}</fieldset></section>`;
		})
		.join("\n");
	return `<!doctype html>
<html lang="en"><head><meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>${escape(page.title)}</title>
<style>${STYLE}</style></head><body><main>
<h1>${escape(page.title)}</h1>
${page.intro ? `<p class="intro">${escape(page.intro)}</p>\n` : ""}<p class="notice" id="notice" hidden>Open the full link from your message to answer these questions.</p>
<p class="intro" id="lead">Each answer saves when you tap a choice. You can change it until it has been received.</p>
${page.html ? `<div class="extra">${page.html}</div>\n` : ""}<div id="questions">
${questions}
</div>
<div id="decided"></div>
</main><script>${SCRIPT}</script></body></html>
`;
}

if (process.argv[1] === fileURLToPath(import.meta.url)) {
	const [input, flag, output] = process.argv.slice(2);
	if (!input || (flag && flag !== "-o") || (flag && !output)) {
		console.error("Usage: questions-page.mjs <spec.json> [-o page.html]");
		process.exit(2);
	}
	try {
		const html = render(JSON.parse(readFileSync(input, "utf8")));
		if (output) writeFileSync(output, html);
		else process.stdout.write(html);
	} catch (error) {
		console.error(error.message);
		process.exit(1);
	}
}
