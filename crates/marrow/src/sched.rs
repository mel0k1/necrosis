const CAPACITY: usize = 8;

pub struct Scheduler {
    queue: [u64; CAPACITY],
    head: usize,
    tail: usize,
    ticks: u64,
}

impl Scheduler {
    pub fn new() -> Self {
        Self {
            queue: [0; CAPACITY],
            head: 0,
            tail: 0,
            ticks: 0,
        }
    }

    pub fn spawn(&mut self, pid: u64) {
        if self.tail - self.head >= CAPACITY {
            return;
        }
        self.queue[self.tail % CAPACITY] = pid;
        self.tail += 1;
    }

    pub fn tick(&mut self) -> u64 {
        if self.head == self.tail {
            return self.ticks;
        }
        let pid = self.queue[self.head % CAPACITY];
        self.head += 1;
        self.queue[self.tail % CAPACITY] = pid;
        self.tail += 1;
        self.ticks += 1;
        self.ticks
    }
}
