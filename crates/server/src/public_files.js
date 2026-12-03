const picker = document.querySelector("input[type=file]");
const list = document.querySelector("#selected-files");
let selected = [];

function updateSelection() {
  const transfer = new DataTransfer();
  list.replaceChildren();
  for (const [index, file] of selected.entries()) {
    transfer.items.add(file);
    const row = document.createElement("li");
    const remove = document.createElement("button");
    remove.type = "button";
    remove.textContent = "Remove";
    remove.onclick = () => {
      selected.splice(index, 1);
      updateSelection();
    };
    row.append(file.name + " (" + file.size + " bytes) ", remove);
    list.append(row);
  }
  picker.files = transfer.files;
  const oversized = selected.some(file => !file.size || file.size > 10 * 1024 * 1024);
  const total = selected.reduce((sum, file) => sum + file.size, 0);
  picker.setCustomValidity(oversized || selected.length > 5 || total > 20 * 1024 * 1024
    ? "Choose up to five nonempty files, at most 10 MiB each and 20 MiB in total." : "");
  picker.form.elements.body.required = !selected.length;
}
picker.onchange = () => {
  selected.push(...picker.files);
  updateSelection();
  picker.reportValidity();
};
updateSelection();
