import {
	bearer,
	boundedBody,
	equal,
	HttpError,
	hash,
	plainLine,
	response,
} from "./shared";

export interface Question {
	askId: string;
	choices: string[];
	allowText: boolean;
}

export interface LiveQuestion {
	askId: string;
	question: string;
	choices: { key: string; label: string }[];
	recommended?: string;
	allowText: boolean;
}

export interface Decided {
	askId: string;
	question: string;
	answer: string;
	note?: string;
	by: "you" | "our team";
	at?: string;
}

// A question the contact could not answer, until we ask it again.
export interface Waiting {
	askId: string;
	question: string;
	note?: string;
	at?: string;
}

// A space's own question set. Once it has one, this set and not the page
// version's binding says which questions are open.
export interface LiveSet {
	questions: LiveQuestion[];
	decided: Decided[];
	// Absent in a set saved before this list was kept.
	waiting?: Waiting[];
	programRefs: string[];
}

export interface AnswerShare {
	id: string;
	ready: boolean;
	questions?: Question[];
	live?: LiveSet;
	answerHash?: string;
	authorize?: (token: string) => Promise<{ by?: string } | undefined>;
}

interface Answer {
	shareId: string;
	askId: string;
	key?: string;
	text?: string;
	revision: number;
	answeredAt: number;
	recordedAt?: number;
	by?: { name: string; ref: string };
	asked?: { question: string; choice?: string };
}

interface Stored {
	answer: Answer;
	etag: string;
}

type AnswerEnv = {
	MEDIA: R2Bucket;
	ANSWER_LIMIT?: RateLimit;
	PROGRAM_LIMIT?: RateLimit;
};

export const NEEDS_CONTEXT = "needs_context";
const ASK_ID = /^[0-9A-Za-z_][0-9A-Za-z_-]{0,63}$/;
const ANSWER_KEY =
	/^answers\/[a-f0-9-]{36}\/[0-9A-Za-z_][0-9A-Za-z_-]{0,63}\.json$/;
const SHARE_ID = /^[a-f0-9-]{36}$/;
const KEYS = ["a", "b", "c", "d"];
const QUESTION_LIMIT = 20;
const TEXT_LIMIT = 2000;
const BODY_LIMIT = 16 * 1024;
const LIST_LIMIT = 40;
const DECIDED_LIMIT = 40;
const PROGRAM_REF_LIMIT = 20;
const PROGRAM = /^[0-9a-f]{8}(?:-[0-9a-f]{4}){3}-[0-9a-f]{12}$/;
const PERSON_REF = /^[\x21-\x7e]{1,64}$/;
// Published pages read "recorded" in a refusal as "received", so only that one
// may say it.
const REFUSALS = {
	recorded: "This answer has already been recorded and can no longer change.",
	changed: "This answer changed meanwhile. Try again.",
	closed: "This question is closed and takes no more answers.",
};
const DIFFERENT =
	"We already received a different answer to this question, so this one was not saved. Reload the page to see it.";
const SEEN_AFTER_MS = 3000;
const VISIBLE = /[^\p{Z}\p{C}\p{M}\p{Default_Ignorable_Code_Point}\u2800]/u;
const encoder = new TextEncoder();

export function answerToken(readToken: string): Promise<string> {
	return hash(`share-answer/1:${readToken}`);
}

export function parseQuestions(value: unknown): Question[] {
	const invalid = () =>
		new HttpError(
			400,
			`Questions must be a list of 1 to ${QUESTION_LIMIT}, each with a distinct ask id and 2 to 4 distinct choice keys from a to d.`,
		);
	if (
		!Array.isArray(value) ||
		value.length < 1 ||
		value.length > QUESTION_LIMIT
	)
		throw invalid();
	const seen = new Set<string>();
	return value.map((item: unknown) => {
		if (typeof item !== "object" || item === null) throw invalid();
		const {
			askId,
			choices,
			allowText = false,
		} = item as Record<string, unknown>;
		if (
			typeof askId !== "string" ||
			!ASK_ID.test(askId) ||
			seen.has(askId) ||
			!Array.isArray(choices) ||
			choices.length < 2 ||
			choices.length > 4 ||
			!choices.every((key) => typeof key === "string" && KEYS.includes(key)) ||
			new Set(choices).size !== choices.length ||
			typeof allowText !== "boolean"
		)
			throw invalid();
		seen.add(askId);
		return { askId, choices: [...choices] as string[], allowText };
	});
}

const fields = (value: unknown): Record<string, unknown> =>
	typeof value === "object" && value !== null && !Array.isArray(value)
		? (value as Record<string, unknown>)
		: {};

function shownText(value: unknown, limit: number, label: string): string {
	const text =
		typeof value === "string" && value.length <= limit
			? cleanText(value, limit * 3, label)
			: undefined;
	if (!text)
		throw new HttpError(
			400,
			`The ${label} is text of 1 to ${limit} characters.`,
		);
	return text;
}

function parseLiveQuestions(value: unknown): LiveQuestion[] {
	if (Array.isArray(value) && !value.length) return [];
	const items = Array.isArray(value) ? value.map(fields) : [];
	const choices = items.map((item) =>
		Array.isArray(item.choices) ? item.choices.map(fields) : [],
	);
	const bound = parseQuestions(
		items.map((item, i) => ({
			askId: item.askId,
			choices: choices[i].map((choice) => choice.key),
			allowText: item.allowText ?? null,
		})),
	);
	return bound.map(({ askId, choices: keys, allowText }, i) => {
		const { question, recommended } = items[i];
		const suggested = keys.find((key) => key === recommended);
		if (recommended !== undefined && !suggested)
			throw new HttpError(400, "Recommend one of the question's own choices.");
		return {
			askId,
			question: shownText(question, 2000, "question"),
			choices: keys.map((key, at) => ({
				key,
				label: shownText(choices[i][at].label, 400, "choice label"),
			})),
			...(suggested ? { recommended: suggested } : {}),
			allowText,
		};
	});
}

const isTime = (at: unknown): at is string =>
	typeof at === "string" &&
	at.length <= 40 &&
	/^\d{4}-\d{2}-\d{2}T/.test(at) &&
	!Number.isNaN(Date.parse(at));

function parseDecided(value: unknown, open: LiveQuestion[]): Decided[] {
	if (!Array.isArray(value) || value.length > DECIDED_LIMIT)
		throw new HttpError(
			400,
			`Decided must be a list of at most ${DECIDED_LIMIT}.`,
		);
	const seen = new Set(open.map((question) => question.askId));
	return value.map(fields).map(({ askId, question, answer, note, by, at }) => {
		if (typeof askId !== "string" || !ASK_ID.test(askId) || seen.has(askId))
			throw new HttpError(
				400,
				"Each decided item needs an ask id used only once and not still open.",
			);
		seen.add(askId);
		if (by !== "you" && by !== "our team")
			throw new HttpError(400, 'Decided by is "you" or "our team".');
		if (at !== undefined && !isTime(at))
			throw new HttpError(400, "Decided at is an ISO time.");
		return {
			askId,
			question: shownText(question, 2000, "question"),
			answer: shownText(answer, 400, "decided answer"),
			...(note === undefined ? {} : { note: shownText(note, 4000, "note") }),
			by,
			...(at === undefined ? {} : { at }),
		};
	});
}

function parseWaiting(value: unknown, taken: { askId: string }[]): Waiting[] {
	if (value === undefined) return [];
	if (!Array.isArray(value) || value.length > QUESTION_LIMIT)
		throw new HttpError(
			400,
			`Waiting must be a list of at most ${QUESTION_LIMIT}.`,
		);
	const seen = new Set(taken.map((item) => item.askId));
	return value.map(fields).map(({ askId, question, note, at }) => {
		if (typeof askId !== "string" || !ASK_ID.test(askId) || seen.has(askId))
			throw new HttpError(
				400,
				"Each waiting item needs an ask id used only once and neither open nor decided.",
			);
		seen.add(askId);
		if (at !== undefined && !isTime(at))
			throw new HttpError(400, "Waiting at is an ISO time.");
		return {
			askId,
			question: shownText(question, 2000, "question"),
			...(note === undefined ? {} : { note: shownText(note, 4000, "note") }),
			...(at === undefined ? {} : { at }),
		};
	});
}

function programId(value: unknown): string | undefined {
	const id = typeof value === "string" ? value.toLowerCase() : "";
	return PROGRAM.test(id) ? id : undefined;
}

export function parseLiveSet(body: Record<string, unknown>): LiveSet {
	const questions = parseLiveQuestions(body.questions);
	const decided = parseDecided(body.decided, questions);
	const waiting = parseWaiting(body.waiting, [...questions, ...decided]);
	const refs = Array.isArray(body.programRefs)
		? body.programRefs.map(programId)
		: [undefined];
	const programRefs = [...new Set(refs.filter((id) => id !== undefined))];
	if (refs.length > PROGRAM_REF_LIMIT || refs.includes(undefined))
		throw new HttpError(
			400,
			`programRefs is a list of at most ${PROGRAM_REF_LIMIT} program ids.`,
		);
	return { questions, decided, waiting, programRefs };
}

const answerPrefix = (shareId: string) => `answers/${shareId}/`;
export const answerObject = (shareId: string, askId: string) =>
	`${answerPrefix(shareId)}${askId}.json`;

export function allowedOrigin(request: Request): string | undefined {
	const origin = request.headers.get("Origin");
	// A page share is served with CSP sandbox, so its own requests carry the
	// opaque origin "null"; the bearer answer token is what authorizes them.
	if (origin === "null" || origin === new URL(request.url).origin)
		return origin;
}

export function withCors(result: Response, origin: string): Response {
	const cors = new Response(result.body, result);
	cors.headers.set("Access-Control-Allow-Origin", origin);
	cors.headers.set("Vary", "Origin");
	return cors;
}

function wellFormed(text: string): boolean {
	try {
		encodeURIComponent(text);
		return true;
	} catch {
		return false;
	}
}

export function cleanText(
	value: unknown,
	limit = TEXT_LIMIT,
	label = "written answer",
): string | undefined {
	if (value === undefined || value === null) return;
	if (typeof value !== "string")
		throw new HttpError(400, `The ${label} must be text.`);
	if (encoder.encode(value).length > limit)
		throw new HttpError(413, `The ${label} is limited to ${limit} bytes.`);
	if (/[\u202a-\u202e\u2066-\u2069]/.test(value))
		throw new HttpError(400, `The ${label} has control characters.`);
	// zm cleans answer text this way before storing it; doing it here keeps the
	// relay's comparison with what zm holds exact.
	const text = value
		.replace(/\r\n?|[\u2028\u2029]/g, "\n")
		.replace(/\p{Default_Ignorable_Code_Point}/gu, "")
		.trim();
	if (
		!wellFormed(text) ||
		[...text].some((char) => {
			const code = char.charCodeAt(0);
			return (
				(code < 32 && char !== "\n" && char !== "\t") ||
				(code >= 127 && code <= 159) ||
				(code >= 0x202a && code <= 0x202e) ||
				(code >= 0x2066 && code <= 0x2069)
			);
		})
	)
		throw new HttpError(400, `The ${label} has control characters.`);
	return text || undefined;
}

async function readBody(request: Request): Promise<Record<string, unknown>> {
	let value: unknown;
	try {
		value = JSON.parse(
			new TextDecoder("utf-8", { fatal: true, ignoreBOM: false }).decode(
				await boundedBody(request, BODY_LIMIT),
			),
		);
	} catch (error) {
		if (error instanceof HttpError) throw error;
		throw new HttpError(400, "Invalid JSON request.");
	}
	if (typeof value !== "object" || value === null || Array.isArray(value))
		throw new HttpError(400, "Invalid JSON request.");
	return value as Record<string, unknown>;
}

async function stored(
	env: AnswerEnv,
	shareId: string,
	askId: string,
): Promise<Stored | undefined> {
	const object = await env.MEDIA.get(answerObject(shareId, askId));
	if (!object) return;
	return { answer: await object.json<Answer>(), etag: object.etag };
}

function view(answer: Answer) {
	return {
		askId: answer.askId,
		key: answer.key ?? null,
		text: answer.text ?? null,
		revision: answer.revision,
		answeredAt: answer.answeredAt,
		recorded: answer.recordedAt !== undefined,
	};
}

const pageView = (answer: Answer) => ({
	...view(answer),
	...(answer.by ? { by: { name: answer.by.name } } : {}),
});

const ownerView = (answer: Answer) => ({
	shareId: answer.shareId,
	...view(answer),
	...(answer.by ? { by: answer.by } : {}),
});

const programView = (answer: Answer) => ({
	...view(answer),
	by: answer.by ?? null,
});

function askOf(body: Record<string, unknown>): string {
	if (typeof body.askId !== "string" || !ASK_ID.test(body.askId))
		throw new HttpError(400, "That question is not part of this page.");
	return body.askId;
}

function openQuestion(
	{ questions, live }: Pick<AnswerShare, "questions" | "live">,
	askId: string,
): Question | undefined {
	if (!live) return questions?.find((item) => item.askId === askId);
	const found = live.questions.find((item) => item.askId === askId);
	return found && { ...found, choices: found.choices.map(({ key }) => key) };
}

function wordsOf(
	{ live }: Pick<AnswerShare, "live">,
	askId: string,
	key?: string,
): Answer["asked"] {
	const found = live?.questions.find((item) => item.askId === askId);
	return (
		found && {
			question: found.question,
			choice: found.choices.find((choice) => choice.key === key)?.label,
		}
	);
}

const sameJson = (one: unknown, other: unknown) =>
	JSON.stringify(one) === JSON.stringify(other);

// An ask keeps its words: an open page still shows them, and a saved answer was
// given to them, so new words under the old id would turn a "yes" into a "no".
export async function keepsWords(
	env: AnswerEnv,
	shareId: string,
	before: LiveSet | undefined,
	live: LiveSet,
): Promise<void> {
	for (const { askId, question, choices } of live.questions) {
		const was = before?.questions.find((item) => item.askId === askId);
		const answer = was
			? undefined
			: (await stored(env, shareId, askId))?.answer;
		if (
			(was && !sameJson([was.question, was.choices], [question, choices])) ||
			(answer?.asked &&
				!sameJson(answer.asked, wordsOf({ live }, askId, answer.key)))
		)
			throw new HttpError(
				409,
				`Question ${askId} has other words than before. Ask a reworded question under a new ask id.`,
			);
	}
}

function chosen(
	body: Record<string, unknown>,
	question: Question,
): Pick<Answer, "key" | "text"> {
	const key = body.key ?? undefined;
	if (
		key !== undefined &&
		(typeof key !== "string" ||
			!(question.choices.includes(key) || key === NEEDS_CONTEXT))
	)
		throw new HttpError(400, "That choice is not offered for this question.");
	const text = cleanText(body.text);
	if (text !== undefined && !question.allowText && key !== NEEDS_CONTEXT)
		throw new HttpError(400, "This question takes a choice only.");
	if (key === undefined && text === undefined)
		throw new HttpError(400, "Pick a choice or write an answer.");
	return {
		...(key === undefined ? {} : { key }),
		...(text === undefined ? {} : { text }),
	};
}

async function save(
	env: AnswerEnv,
	shareId: string,
	askId: string,
	given: Pick<Answer, "key" | "text" | "by" | "asked">,
	earlier: Stored | undefined,
	seen?: number,
): Promise<
	| { answer: Answer; refused?: undefined }
	| { answer?: Answer; refused: "recorded" | "changed" }
> {
	const revision = earlier?.answer.revision ?? 0;
	if (earlier?.answer.recordedAt !== undefined)
		return { answer: earlier.answer, refused: "recorded" };
	if (seen !== undefined && seen !== revision)
		return { answer: earlier?.answer, refused: "changed" };
	const answer: Answer = {
		shareId,
		askId,
		...given,
		revision: revision + 1,
		answeredAt: Date.now(),
	};
	const written = await env.MEDIA.put(
		answerObject(shareId, askId),
		JSON.stringify(answer),
		{
			customMetadata: { state: "pending" },
			onlyIf: earlier
				? { etagMatches: earlier.etag }
				: { etagDoesNotMatch: "*" },
		},
	);
	if (written) return { answer };
	const latest = (await stored(env, shareId, askId))?.answer;
	return {
		answer: latest,
		refused: latest?.recordedAt === undefined ? "changed" : "recorded",
	};
}

function received(body: Record<string, unknown>, answer?: Answer): string {
	const same =
		(body.key ?? undefined) === answer?.key &&
		cleanText(body.text) === answer?.text;
	return same ? REFUSALS.recorded : DIFFERENT;
}

// A page does not say what it saw, so the server notes each browser it has
// shown another person's answer. A published page can have its next save
// already waiting; one that close behind the refusal is not a new choice.
async function shownTo(
	request: Request,
	env: AnswerEnv,
	{ shareId, askId, revision }: Answer,
): Promise<boolean> {
	const browser = await hash(
		`${bearer(request)} ${request.headers.get("User-Agent")}`,
	);
	const note = `shown/${shareId}/${askId}/${revision}/${browser}`;
	const shown = await env.MEDIA.head(note);
	if (shown) return Date.now() - shown.uploaded.getTime() >= SEEN_AFTER_MS;
	// The refusal must be read even if its note could not be written.
	await env.MEDIA.put(note, "", {
		onlyIf: { etagDoesNotMatch: "*" },
	}).catch(() => undefined);
	return false;
}

async function submit(
	request: Request,
	env: AnswerEnv,
	share: AnswerShare,
): Promise<Response> {
	const body = await readBody(request);
	const askId = askOf(body);
	const question = openQuestion(share, askId);
	if (!question && !share.live)
		throw new HttpError(400, "That question is not part of this page.");
	const given = question && chosen(body, question);
	const earlier = await stored(env, share.id, askId);
	if (earlier?.answer.recordedAt !== undefined)
		throw new HttpError(409, received(body, earlier.answer));
	if (!given) throw new HttpError(409, REFUSALS.closed);
	if (earlier?.answer.by && !(await shownTo(request, env, earlier.answer))) {
		const { by, key, text } = earlier.answer;
		const label =
			key === NEEDS_CONTEXT
				? "I can't answer this"
				: wordsOf(share, askId, key)?.choice;
		const answer = [label, text].filter(Boolean).join(": ");
		// Tapping the choice already picked sends nothing on a published page.
		const again = question?.allowText
			? "press Save note"
			: "pick another choice, then yours again";
		// 412, because published pages repeat a 409 or lock the question on one.
		throw new HttpError(
			412,
			`${by.name} already answered this: “${answer}”. Yours was not saved. To use yours instead, ${again}.`,
		);
	}
	const asked = wordsOf(share, askId, given.key);
	const saved = await save(env, share.id, askId, { ...given, asked }, earlier);
	if (saved.refused)
		throw new HttpError(
			409,
			saved.refused === "recorded"
				? received(body, saved.answer)
				: REFUSALS.changed,
		);
	return response(pageView(saved.answer));
}

async function savedAnswers(
	env: AnswerEnv,
	shareId: string,
	questions: { askId: string }[],
): Promise<Answer[]> {
	const asks = [...new Set(questions.map(({ askId }) => askId))];
	const found = await Promise.all(
		asks.map((askId) => stored(env, shareId, askId)),
	);
	return found.flatMap((item) => (item ? [item.answer] : []));
}

async function current(env: AnswerEnv, share: AnswerShare): Promise<Response> {
	const { questions = [], live } = share;
	if (!live) {
		const answers = await savedAnswers(env, share.id, questions);
		return response({ answers: answers.map(pageView) });
	}
	// An answer outlives its question's place in the set, and then carries the
	// words it answered, so the page can still say what became of it.
	const prefix = answerPrefix(share.id);
	const { objects } = await env.MEDIA.list({ prefix });
	const answers = await savedAnswers(env, share.id, [
		...live.questions,
		...objects.map(({ key }) => ({ askId: key.slice(prefix.length, -5) })),
	]);
	return response({
		answers: answers.map((answer) => ({
			...pageView(answer),
			...(openQuestion(share, answer.askId) ? {} : answer.asked),
		})),
		questions: live.questions,
		decided: live.decided,
		waiting: live.waiting ?? [],
	});
}

async function programSubmit(
	request: Request,
	env: AnswerEnv,
	space: { id: string; live: LiveSet },
): Promise<Response> {
	const refuse = (code: keyof typeof REFUSALS, answer?: Answer) =>
		response(
			{
				error: REFUSALS[code],
				code,
				...(answer ? { answer: programView(answer) } : {}),
			},
			409,
		);
	const body = await readBody(request);
	const askId = askOf(body);
	const { revision } = body;
	if (
		typeof revision !== "number" ||
		!Number.isSafeInteger(revision) ||
		revision < 0
	)
		throw new HttpError(400, "Name the revision you saw, 0 for none.");
	const { name, ref } = fields(body.by);
	if (typeof ref !== "string" || !PERSON_REF.test(ref))
		throw new HttpError(400, "Say who answered: by takes a name and a ref.");
	const by = { name: plainLine(name, 80, "A name"), ref };
	if (!VISIBLE.test(by.name))
		throw new HttpError(400, "A name needs something visible in it.");
	const question = openQuestion(space, askId);
	if (!question) return refuse("closed");
	const picked = chosen(body, question);
	const given = { ...picked, by, asked: wordsOf(space, askId, picked.key) };
	const earlier = await stored(env, space.id, askId);
	const saved = await save(env, space.id, askId, given, earlier, revision);
	return saved.refused
		? refuse(saved.refused, saved.answer)
		: response(programView(saved.answer));
}

// The caller has already checked the program credential.
export async function programAnswers(
	request: Request,
	env: AnswerEnv,
	url: URL,
	load: (
		program: string,
	) => Promise<{ id: string; live?: LiveSet } | undefined>,
): Promise<Response> {
	const path = /^\/api\/v1\/programs\/([^/]+)\/answers$/.exec(url.pathname);
	if (!path) throw new HttpError(404, "Not found.");
	if (request.method !== "GET" && request.method !== "POST")
		throw new HttpError(405, "Method not allowed.");
	const program = programId(path[1]);
	if (program) {
		const limit = await env.PROGRAM_LIMIT?.limit({ key: program });
		if (limit?.success === false)
			throw new HttpError(429, "Too many requests. Wait a minute.");
	}
	const space = program ? await load(program) : undefined;
	if (!space?.live) throw new HttpError(404, "Program unavailable.");
	const { id, live } = space;
	if (request.method === "GET")
		return response({
			questions: live.questions,
			decided: live.decided,
			waiting: live.waiting ?? [],
			answers: (await savedAnswers(env, id, live.questions)).map(programView),
		});
	try {
		return await programSubmit(request, env, { id, live });
	} catch (error) {
		// An answer that is too long is a bad answer here, not a 413.
		if (error instanceof HttpError) throw new HttpError(400, error.message);
		throw error;
	}
}

export async function recipientAnswers(
	request: Request,
	env: AnswerEnv,
	shareId: string,
	load: () => Promise<AnswerShare>,
): Promise<Response> {
	const origin = allowedOrigin(request);
	if (!origin)
		throw new HttpError(403, "Answers are accepted only from the page itself.");
	try {
		if (request.method === "OPTIONS")
			return withCors(
				new Response(null, {
					status: 204,
					headers: {
						"Access-Control-Allow-Methods": "GET, POST",
						"Access-Control-Allow-Headers": "Authorization, Content-Type",
						"Access-Control-Max-Age": "600",
					},
				}),
				origin,
			);
		if (request.method !== "GET" && request.method !== "POST")
			throw new HttpError(405, "Method not allowed.");
		const ip = request.headers.get("CF-Connecting-IP") ?? "unknown";
		const limit = await env.ANSWER_LIMIT?.limit({ key: `${shareId} ${ip}` });
		if (limit?.success === false)
			throw new HttpError(429, "Too many answers at once. Wait a minute.");
		const share = await load();
		if (!share.ready || !(share.questions?.length || share.live))
			throw new HttpError(404, "Share unavailable.");
		const token = bearer(request);
		const author = share.authorize
			? await share.authorize(token)
			: share.answerHash && (await equal(await hash(token), share.answerHash))
				? {}
				: undefined;
		if (!author) throw new HttpError(401, "Open the full link to answer.");
		// The asks are held for the space's one contact; a reader's own key can
		// comment but never answer for them.
		if (author.by)
			throw new HttpError(403, "Only the main link answers these questions.");
		const result =
			request.method === "POST"
				? await submit(request, env, share)
				: await current(env, share);
		return withCors(result, origin);
	} catch (error) {
		if (error instanceof HttpError)
			return withCors(response({ error: error.message }, error.status), origin);
		throw error;
	}
}

async function list(env: AnswerEnv, url: URL): Promise<Response> {
	const share = url.searchParams.get("share");
	const state = url.searchParams.get("state") ?? "pending";
	const after = url.searchParams.get("after");
	if (
		(share !== null && !SHARE_ID.test(share)) ||
		(after !== null && !ANSWER_KEY.test(after)) ||
		!["pending", "recorded", "all"].includes(state)
	)
		throw new HttpError(
			400,
			"Use share=ID, state=pending, recorded or all, and after=the next value from a previous page.",
		);
	const prefix = share ? answerPrefix(share) : "answers/";
	const keys: string[] = [];
	let cursor: string | undefined;
	let more = false;
	do {
		const page = await env.MEDIA.list({
			prefix,
			cursor,
			...(after && !cursor ? { startAfter: after } : {}),
			include: ["customMetadata"],
		});
		const objects = page.objects;
		for (let i = 0; i < objects.length; i += 1) {
			const object = objects[i];
			if (state !== "all" && object.customMetadata?.state !== state) continue;
			if (keys.length === LIST_LIMIT) {
				more = true;
				break;
			}
			keys.push(object.key);
		}
		cursor = page.truncated ? page.cursor : undefined;
		if (more) break;
	} while (cursor);
	const answers = await Promise.all(
		keys.map(async (key) => {
			const object = await env.MEDIA.get(key);
			return object ? await object.json<Answer>() : undefined;
		}),
	);
	return response({
		answers: answers.flatMap((answer) =>
			answer
				? [
						{
							...ownerView(answer),
							recordedAt: answer.recordedAt ?? null,
						},
					]
				: [],
		),
		more,
		next: more ? (keys.at(-1) ?? null) : null,
	});
}

async function markRecorded(
	request: Request,
	env: AnswerEnv,
	shareId: string,
	askId: string,
): Promise<Response> {
	const { revision } = await readBody(request);
	if (typeof revision !== "number" || !Number.isSafeInteger(revision))
		throw new HttpError(400, "Name the revision you recorded.");
	const earlier = await stored(env, shareId, askId);
	if (!earlier) throw new HttpError(404, "No answer for that question.");
	if (earlier.answer.recordedAt !== undefined) {
		if (earlier.answer.revision !== revision)
			throw new HttpError(409, "A different revision was recorded.");
		return response({
			...ownerView(earlier.answer),
			recordedAt: earlier.answer.recordedAt,
		});
	}
	if (earlier.answer.revision !== revision)
		return response(
			{
				error: "The answer changed after you read it. Read it again.",
				answer: ownerView(earlier.answer),
			},
			409,
		);
	const answer = { ...earlier.answer, recordedAt: Date.now() };
	const written = await env.MEDIA.put(
		answerObject(shareId, askId),
		JSON.stringify(answer),
		{
			customMetadata: { state: "recorded" },
			onlyIf: { etagMatches: earlier.etag },
		},
	);
	if (!written)
		throw new HttpError(
			409,
			"The answer changed after you read it. Read it again.",
		);
	return response({ ...ownerView(answer), recordedAt: answer.recordedAt });
}

export async function ownerAnswers(
	request: Request,
	env: AnswerEnv,
	url: URL,
): Promise<Response> {
	if (url.pathname === "/api/v1/answers" && request.method === "GET")
		return list(env, url);
	const match =
		/^\/api\/v1\/answers\/([a-f0-9-]{36})\/([0-9A-Za-z_-]{1,64})\/recorded$/.exec(
			url.pathname,
		);
	if (match && request.method === "POST")
		return markRecorded(request, env, match[1], match[2]);
	if (match || url.pathname === "/api/v1/answers")
		throw new HttpError(405, "Method not allowed.");
	throw new HttpError(404, "Not found.");
}
