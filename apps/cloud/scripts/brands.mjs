import fork from "../../../crates/fork-brand/brand.json" with { type: "json" };
import { showAsk } from "./relay.mjs";

export const DEFAULT_BRAND = fork.slug;

// The ids in src/brands.ts, which Node cannot import here. The server ignores
// an id it does not know on a share, so the page would silently wear the default.
export const BRAND_IDS = [DEFAULT_BRAND, "jacks", "sengi", "mezze", "potluck"];

// By zm project, or by project/area where an area is a product of its own.
const PROJECT_BRANDS = {
	oncall: "jacks",
	sengi: "sengi",
	zm: "mezze",
	"zm/potluck": "potluck",
	[`zm/${DEFAULT_BRAND}`]: DEFAULT_BRAND,
};

export function checkBrand(brand) {
	if (!BRAND_IDS.includes(brand))
		throw new Error(
			`There is no brand "${brand}". A brand is one of ${BRAND_IDS.join(", ")}.`,
		);
	return brand;
}

function show(zm, kind, id) {
	const result = zm([kind, "show", "--json", "--", id]);
	if (!result.ok) throw new Error(`zm ${kind} show ${id}: ${result.output}`);
	return JSON.parse(result.output);
}

// Asks and work items name their project by id; its slug is in the project. An
// ask filed on a work item seldom names an area itself: its item does.
function places(zm, { asks, workItem, project }) {
	const found = asks.map((askId) => {
		const ask = showAsk(zm, askId);
		const work = !ask.area && ask.subject?.work;
		return work ? { ...ask, area: show(zm, "work", work).area } : ask;
	});
	if (workItem && !project) found.push(show(zm, "work", workItem));
	const names = found.map(({ project: id, area }) => {
		if (!id) throw new Error("zm named no project for an ask or work item");
		const { slug } = show(zm, "project", id);
		return area ? `${slug}/${area}` : slug;
	});
	if (project) names.push(project);
	return [...new Set(names)];
}

const placeBrand = (place) =>
	[place, place.split("/")[0]]
		.filter((name) => Object.hasOwn(PROJECT_BRANDS, name))
		.map((name) => PROJECT_BRANDS[name])[0];

export function pageBrand(zm, { brand, project, workItem, asks = [] }) {
	if (brand !== undefined) return checkBrand(brand);
	const stop = (why) => {
		throw new Error(
			`Nothing was shared: cannot tell which brand this page should wear (${why}). Pass --brand with one of ${BRAND_IDS.join(", ")}.`,
		);
	};
	let names;
	try {
		names = places(zm, { asks, workItem, project });
	} catch (error) {
		stop(error.message);
	}
	if (!names.length) return DEFAULT_BRAND;
	const unknown = names.filter((name) => !placeBrand(name));
	if (unknown.length) stop(`no brand is set for project ${unknown.join(", ")}`);
	const brands = new Set(names.map(placeBrand));
	if (brands.size > 1)
		stop(`it belongs to projects with different brands: ${names.join(", ")}`);
	return [...brands][0];
}
