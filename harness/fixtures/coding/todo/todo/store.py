import json
import os


class TodoStore:
    """Todos kept in a JSON file: a list of {"id", "title", "done"} objects."""

    def __init__(self, path):
        self.path = path
        self.items = self._load()

    def _load(self):
        if not os.path.exists(self.path):
            return []
        with open(self.path, encoding="utf-8") as handle:
            return json.load(handle)

    def save(self):
        with open(self.path, "w", encoding="utf-8") as handle:
            json.dump(self.items, handle, indent=2)

    def add(self, title):
        todo_id = len(self.items) + 1
        self.items.append({"id": todo_id, "title": title, "done": False})
        self.save()
        return todo_id

    def find(self, todo_id):
        for item in self.items:
            if item["id"] == todo_id:
                return item
        raise KeyError(todo_id)

    def done(self, todo_id):
        self.find(todo_id)["done"] = True
        self.save()

    def delete(self, todo_id):
        self.items.remove(self.find(todo_id))
        self.save()

    def list(self, include_done=False):
        return [item for item in self.items if include_done or not item["done"]]
