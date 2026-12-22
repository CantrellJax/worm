import fork from "../../../crates/fork-brand/brand.json" with { type: "json" };
import { showAsk } from "./relay.mjs";

export const DEFAULT_BRAND = fork.slug;

// The ids in src/brands.ts, which Node cannot import here. The server ignores
// an id it does not know on a share, so the page would silently wear the default.
export const BRAND_IDS = [DEFAULT_BRAND, "jacks", "sengi", "mezze", "potluck"];

const PROJECT_BRANDS = {
	oncall: "jacks",
	sengi: "sengi",
	zm: "mezze",
	potluck: "potluck",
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

// Asks and work items name their project by id; its slug is in the project.
function projectSlugs(zm, { asks, workItem, project }) {
	const ids = asks.map((askId) => showAsk(zm, askId).project);
	if (workItem && !project) ids.push(show(zm, "work", workItem).project);
	const slugs = [...new Set(ids)].map((id) => {
		if (!id) throw new Error("zm named no project for an ask or work item");
		return show(zm, "project", id).slug;
	});
	if (project) slugs.push(project.split("/")[0]);
	return [...new Set(slugs)];
}

export function pageBrand(zm, { brand, project, workItem, asks = [] }) {
	if (brand !== undefined) return checkBrand(brand);
	const stop = (why) => {
		throw new Error(
			`Nothing was shared: cannot tell which brand this page should wear (${why}). Pass --brand with one of ${BRAND_IDS.join(", ")}.`,
		);
	};
	let slugs;
	try {
		slugs = projectSlugs(zm, { asks, workItem, project });
	} catch (error) {
		stop(error.message);
	}
	if (!slugs.length) return DEFAULT_BRAND;
	const unknown = slugs.filter((slug) => !Object.hasOwn(PROJECT_BRANDS, slug));
	if (unknown.length) stop(`no brand is set for project ${unknown.join(", ")}`);
	const brands = new Set(slugs.map((slug) => PROJECT_BRANDS[slug]));
	if (brands.size > 1)
		stop(`it belongs to projects with different brands: ${slugs.join(", ")}`);
	return [...brands][0];
}
