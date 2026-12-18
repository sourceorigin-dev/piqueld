/** Parses a name, assigning `JSON.parse`'s `any` to a `string`. */
export function parseName(text: string): string {
  const name: string = JSON.parse(text);
  return name;
}
