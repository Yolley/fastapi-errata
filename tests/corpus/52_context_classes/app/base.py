from app.errors import NotFound


class Pipeline:
    def run(self) -> None:
        self.prepare()
        self.step()

    def prepare(self) -> None:
        return None

    def step(self) -> None:
        raise NotFound()


class Quiet(Pipeline):
    def step(self) -> None:
        return None
