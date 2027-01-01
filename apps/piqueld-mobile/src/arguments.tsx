import { Button, Field } from "./ui.tsx";

/**
 * The rows of a section that edit a command’s arguments, one per field. The
 * first one is called `first`, if it isn’t an argument. At least `least` stay.
 */
export function argumentRows(
  values: readonly string[],
  onChange: (values: string[]) => void,
  first?: string,
  least = 0,
) {
  const name = (at: number) =>
    at === 0 && first !== undefined
      ? first
      : `Argument ${String(first === undefined ? at + 1 : at)}`;
  return [
    ...values.map((value, at) => (
      <Field
        key={at}
        label={name(at)}
        placeholder={name(at)}
        autoCorrect={false}
        autoCapitalize="none"
        value={value}
        onChangeText={(text) => {
          onChange(values.map((other, index) => (index === at ? text : other)));
        }}
      />
    )),
    <Button
      key="add"
      title={
        values.length === 0 && first !== undefined ? `Add ${first.toLowerCase()}` : "Add argument"
      }
      onPress={() => {
        onChange([...values, ""]);
      }}
    />,
    values.length > least ? (
      <Button
        key="remove"
        title="Remove last"
        onPress={() => {
          onChange(values.slice(0, -1));
        }}
      />
    ) : null,
  ];
}
