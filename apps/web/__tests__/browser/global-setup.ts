import { film, makeFilm, shortFilm, twoSoundFilm } from "./films";

export default function globalSetup() {
	for (const each of [film, shortFilm, twoSoundFilm]) makeFilm(each);
}
