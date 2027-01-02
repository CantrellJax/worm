import { readFileSync } from "node:fs";
import { PutObjectCommand, S3Client } from "@aws-sdk/client-s3";
import { db } from "@cap/database";
import { hashPassword } from "@cap/database/crypto";
import { nanoId } from "@cap/database/helpers";
import {
	organizationMembers,
	organizations,
	users,
	videos,
} from "@cap/database/schema";
import { serverEnv } from "@cap/env";
import { Organisation, User, Video } from "@cap/web-domain";
import { test as base, expect, type Locator } from "@playwright/test";
import { encode } from "next-auth/jwt";
import { film } from "./films";

export { expect };

/** Cap's own answer, not another site's that Cap passes on. */
export const isFromCap = (url: string) =>
	url.startsWith(`${serverEnv().WEB_URL}/`) && !url.includes("/_proxy/");

type Person = { id: User.UserId; name: string; email: string };
type Owner = Person & { organizationId: Organisation.OrganisationId };
type FilmOptions = { name?: string; password?: string; public?: boolean };

const DEFAULT_NOTIFICATIONS = {
	pauseComments: false,
	pauseReplies: false,
	pauseViews: false,
	pauseReactions: false,
};

async function createOwner(browserName: string): Promise<Owner> {
	const id = User.UserId.make(nanoId());
	const organizationId = Organisation.OrganisationId.make(nanoId());
	const owner = {
		id,
		organizationId,
		name: "Film Owner",
		email: `${browserName}-${id}@example.com`,
	};
	await db()
		.insert(users)
		.values({
			id,
			name: owner.name,
			email: owner.email,
			emailVerified: new Date(),
			stripeSubscriptionStatus: "active",
			activeOrganizationId: organizationId,
			defaultOrgId: organizationId,
			onboarding_completed_at: new Date(),
			preferences: {
				notifications: DEFAULT_NOTIFICATIONS,
				passkeyPromptDismissedAt: new Date().toISOString(),
			},
		});
	await db()
		.insert(organizations)
		.values({ id: organizationId, name: "Film Studio", ownerId: id });
	await db()
		.insert(organizationMembers)
		.values({ id: nanoId(), userId: id, organizationId, role: "owner" });
	return owner;
}

const putFilm = (key: string, path: string) => {
	const env = serverEnv();
	return new S3Client({
		endpoint: env.S3_INTERNAL_ENDPOINT,
		region: env.CAP_AWS_REGION,
		forcePathStyle: true,
		credentials: {
			accessKeyId: env.CAP_AWS_ACCESS_KEY ?? "",
			secretAccessKey: env.CAP_AWS_SECRET_KEY ?? "",
		},
	}).send(
		new PutObjectCommand({
			Bucket: env.CAP_AWS_BUCKET,
			Key: key,
			Body: readFileSync(path),
			ContentType: "video/mp4",
		}),
	);
};

async function createFilm(owner: Owner, options: FilmOptions) {
	const id = Video.VideoId.make(nanoId());
	await putFilm(`${owner.id}/${id}/result.mp4`, film.path);
	await db()
		.insert(videos)
		.values({
			id,
			ownerId: owner.id,
			orgId: owner.organizationId,
			name: options.name ?? "Three colours",
			source: { type: "desktopMP4" },
			duration: film.seconds,
			width: 640,
			height: 360,
			fps: 30,
			public: options.public ?? true,
			password: options.password
				? await hashPassword(options.password)
				: undefined,
			transcriptionStatus: "NO_AUDIO",
		});
	return id;
}

/**
 * Resolves once React answers this element. A click or a typed word that comes
 * before that is lost, which a person never notices and a test always does.
 */
export async function ready(element: Locator) {
	await element.evaluate(
		(node) =>
			new Promise<void>((resolve) => {
				const check = () => {
					if (Object.keys(node).some((key) => key.startsWith("__reactProps$")))
						resolve();
					else requestAnimationFrame(check);
				};
				check();
			}),
	);
	return element;
}

export const test = base.extend<{
	failures: undefined;
	owner: Owner;
	addFilm: (options?: FilmOptions) => Promise<Video.VideoId>;
	signInAs: (person: Person) => Promise<void>;
}>({
	owner: async ({ browserName }, use) => {
		await use(await createOwner(browserName));
	},
	addFilm: async ({ owner }, use) => {
		await use((options = {}) => createFilm(owner, options));
	},
	signInAs: async ({ context }, use) => {
		await use(async ({ id, name, email }) => {
			const value = await encode({
				token: { id, name, email, sessionVersion: 0 },
				secret: process.env.NEXTAUTH_SECRET ?? "",
			});
			await context.addCookies([
				{
					name: "next-auth.session-token",
					value,
					domain: "localhost",
					path: "/",
					httpOnly: true,
					secure: true,
					sameSite: "None",
				},
			]);
		});
	},
	// A page that throws, or that Cap's own server answers with a 5xx, fails
	// the test even when everything it checked was there.
	failures: [
		async ({ context }, use) => {
			const failures: string[] = [];
			context.on("weberror", (error) =>
				failures.push(`${error.page()?.url()}: ${error.error().stack}`),
			);
			context.on("response", (response) => {
				if (response.status() >= 500 && isFromCap(response.url()))
					failures.push(`${response.status()} ${response.url()}`);
			});
			await use(undefined);
			expect(failures).toEqual([]);
		},
		{ auto: true },
	],
});
