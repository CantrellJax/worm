import { film, makeFilm, shortFilm, shortWebm } from "./films";

export default function globalSetup() {
	for (const each of [film, shortFilm, shortWebm]) makeFilm(each);
}
