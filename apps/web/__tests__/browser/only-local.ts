const LOCAL_HOSTS = ["localhost", "127.0.0.1", "[::1]"];
const DATABASE = "/cap_browser_tests";

function localUrl(name: string) {
	const value = process.env[name];
	const url = value && URL.canParse(value) ? new URL(value) : null;
	if (!url || !LOCAL_HOSTS.includes(url.hostname))
		throw Error(
			`The browser tests write to what ${name} names, so it has to be set to an address on this machine`,
		);
	return url;
}

/**
 * The tests add people, films and files, and a developer's .env often names
 * real services. Throws unless everything they write to is on this machine.
 */
export function onlyLocal() {
	localUrl("S3_INTERNAL_ENDPOINT");
	localUrl("S3_PUBLIC_ENDPOINT");
	if (localUrl("DATABASE_URL").pathname !== DATABASE)
		throw Error(
			`The browser tests only run on a database called ${DATABASE.slice(1)}`,
		);
	return {
		webUrl: localUrl("WEB_URL").origin,
		outsideUrl: localUrl("RESEND_BASE_URL").origin,
	};
}
