//! IPC 명령군 동시성 상한(AU2·DI2·EQ2).
//!
//! 현행 게이트는 세 종류다: ① 중량 읽기군(classify·read·skill·
//! scan·eval·ollama) ② 쓰기·전송군(업체 키 쓰기, 온보딩·기록·
//! 메모리·설정·MCP 쓰기, chat_send·chat_stream_start·
//! provider_test 전송군) ③ 닫기군(app_close_after_cancel).
//! 명령군별 세마포어(동시 실행 상한)+큐 상한(대기 허용 수)을 둔다.
//! 예약(`try_reserve`)은 호출 스레드에서 즉시 판정한다: 실행+대기
//! 합계가 상한을 넘으면 큐에 넣지 않고 게이트별 오류 코드
//! (읽기·쓰기·닫기 SESSION_BUSY, 전송 STREAM_LIMIT)로 즉시
//! 거부한다. 예약에 성공한 작업만 블로킹 스레드에서 실행 permit을
//! 기다리므로, 무한 IPC 호출로 스레드·메모리·파일 읽기가 쌓이지
//! 않는다. 대기에는 상한 시간(기본 30초)이 있어 permit을 못 받으면
//! 예약을 반납하고 같은 코드로 거부하며, 실행 직전에는 종료
//! 마감(closing)을 다시 검사해 종료 판정 뒤에 큐에서 깨어난
//! 작업이 새로 시작되지 않는다(닫기군 자체는 예외).
//! 전송군의 DB 리스 상한(MAX_CONCURRENT_STREAMS=2)은 실호출
//! 실행을 묶고, 이 게이트는 준비 구간(검증·분류·기록)까지 포함한
//! IPC 진입 자체를 묶는다. 서비스 begin_send_op의 admitted
//! 상한이 내부 호출 경로까지 같은 경계를 지킨다(EQ2 결함1).
//! 동기 명령은 app_get_info·fields_list·chat_cancel만 남았고
//! 전부 짧은 메모리·DB 단건 연산이라 세마포어를 걸지 않는다.

use std::collections::BTreeSet;
use std::sync::{Condvar, Mutex};
use std::time::{Duration, Instant};

use crate::error::{err, ApiResult};

struct GateState {
    /// 예약된 전체(실행 중 + 실행 대기).
    admitted: usize,
    /// 지금 실행 중인 수.
    running: usize,
    /// 다음 예약 순번(SU6 공정성). Condvar notify_all만으로는
    /// 늦게 예약한 작업이 먼저 기다리던 작업을 추월할 수 있어,
    /// 예약 순서표(ticket)로 실행 순서를 정한다.
    next_ticket: u64,
    /// 아직 실행 permit을 받지 못한 예약 순번들.
    pending: BTreeSet<u64>,
}

pub struct HeavyGate {
    limit: usize,
    queue_max: usize,
    wait_timeout: Duration,
    error_code: &'static str,
    error_message: &'static str,
    state: Mutex<GateState>,
    cond: Condvar,
}

/// 실행 permit 대기 상한 기본값. 큐에 들어간 작업이 앞 작업의
/// 장기 실행 뒤에 무기한 매달리지 않게 한다(EQ2 결함6).
pub const DEFAULT_GATE_WAIT_TIMEOUT: Duration = Duration::from_secs(30);

impl HeavyGate {
    pub const fn new(limit: usize, queue_max: usize) -> Self {
        Self::with_error(
            limit,
            queue_max,
            "SESSION_BUSY",
            "같은 종류의 요청이 이미 많이 진행 중입니다. 잠시 뒤 다시 시도해 주세요.",
        )
    }

    /// 거부 오류 코드를 명령군에 맞게 지정한다(전송군은
    /// STREAM_LIMIT, 나머지는 SESSION_BUSY).
    pub const fn with_error(
        limit: usize,
        queue_max: usize,
        error_code: &'static str,
        error_message: &'static str,
    ) -> Self {
        Self {
            limit,
            queue_max,
            wait_timeout: DEFAULT_GATE_WAIT_TIMEOUT,
            error_code,
            error_message,
            state: Mutex::new(GateState {
                admitted: 0,
                running: 0,
                next_ticket: 0,
                pending: BTreeSet::new(),
            }),
            cond: Condvar::new(),
        }
    }

    #[cfg(test)]
    const fn with_wait_timeout(mut self, wait_timeout: Duration) -> Self {
        self.wait_timeout = wait_timeout;
        self
    }

    /// 종료 마감 중이면 예약 전에 즉시 거부한다(SU7). 게이트별
    /// 오류 코드를 유지한다.
    pub fn check_open(&self, closing: bool) -> ApiResult<()> {
        if closing {
            return Err(err(
                self.error_code,
                "종료 처리 중이라 이 요청은 시작하지 않았습니다.".to_string(),
            ));
        }
        Ok(())
    }

    /// 실행+대기 합계가 상한(limit+queue_max) 안이면 예약하고,
    /// 넘으면 즉시 거부한다(큐에 무한히 쌓지 않는다).
    pub fn try_reserve(&self) -> ApiResult<HeavyReservation<'_>> {
        let mut state = self
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if state.admitted >= self.limit + self.queue_max {
            return Err(err(self.error_code, self.error_message.to_string()));
        }
        state.admitted += 1;
        let ticket = state.next_ticket;
        state.next_ticket = state.next_ticket.wrapping_add(1);
        state.pending.insert(ticket);
        Ok(HeavyReservation {
            gate: self,
            finished: false,
            ticket,
            // 대기 마감 기점은 run() 호출이 아니라 예약 시점이다
            // (SU6): 스레드 생성 지연까지 대기 시간에 포함한다.
            reserved_at: Instant::now(),
        })
    }
}

/// 예약 1건. `run`으로 실행 permit을 기다려 작업을 수행한다.
/// 실행 없이 버려지면 예약만 반납한다.
pub struct HeavyReservation<'a> {
    gate: &'a HeavyGate,
    finished: bool,
    ticket: u64,
    reserved_at: Instant,
}

impl HeavyReservation<'_> {
    pub fn run<T, F: FnOnce() -> T>(self, work: F) -> ApiResult<T> {
        self.run_checked(|| true, work)
    }

    /// 실행 permit을 대기 상한 안에서 기다리고, permit을 받은
    /// 직후 `still_open`으로 종료 마감을 다시 검사한다. 대기
    /// 시간 초과·종료 마감이면 작업을 실행하지 않고 예약을
    /// 반납한 뒤 게이트 오류 코드로 거부한다(EQ2 결함6).
    pub fn run_checked<T, F: FnOnce() -> T>(
        mut self,
        still_open: impl Fn() -> bool,
        work: F,
    ) -> ApiResult<T> {
        {
            let mut state = self
                .gate
                .state
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            // 마감은 예약 시점부터 잰다(SU6).
            let deadline = self.reserved_at + self.gate.wait_timeout;
            loop {
                // 이미 종료 마감이면 permit을 기다리지 않고 즉시
                // 거부한다(SU7).
                if !still_open() {
                    state.pending.remove(&self.ticket);
                    state.admitted = state.admitted.saturating_sub(1);
                    self.finished = true;
                    self.gate.cond.notify_all();
                    return Err(err(
                        self.gate.error_code,
                        "종료 처리 중이라 이 요청은 시작하지 않았습니다.".to_string(),
                    ));
                }
                // 공정성(SU6): 내 앞 순번 대기자가 빈 permit 수보다
                // 적을 때만 실행한다. 늦게 온 작업이 먼저 기다리던
                // 작업을 추월하지 못한다.
                let available = self.gate.limit.saturating_sub(state.running);
                let ahead = state.pending.iter().take_while(|t| **t < self.ticket).count();
                if available > 0 && ahead < available {
                    // 위 closing 검사가 permit 확정과 같은 잠금
                    // 구간에 있어 TOCTOU 창이 잠금 해제 뒤 검사보다
                    // 좁다(SU7).
                    state.pending.remove(&self.ticket);
                    state.running += 1;
                    break;
                }
                let remaining = deadline.saturating_duration_since(Instant::now());
                if remaining.is_zero() {
                    state.pending.remove(&self.ticket);
                    state.admitted = state.admitted.saturating_sub(1);
                    self.finished = true;
                    self.gate.cond.notify_all();
                    return Err(err(
                        self.gate.error_code,
                        "앞 요청이 오래 걸려 이 요청은 시작하지 않았습니다. 잠시 뒤 다시 시도해 주세요."
                            .to_string(),
                    ));
                }
                let (next, _timeout) = self
                    .gate
                    .cond
                    .wait_timeout(state, remaining)
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                state = next;
            }
        }
        // 작업이 패닉해도 permit·예약이 반납되도록 Drop 가드를 쓴다.
        struct Finish<'a, 'b>(&'b mut HeavyReservation<'a>);
        impl Drop for Finish<'_, '_> {
            fn drop(&mut self) {
                self.0.finish_running();
            }
        }
        let _finish = Finish(&mut self);
        Ok(work())
    }

    fn finish_running(&mut self) {
        if self.finished {
            return;
        }
        self.finished = true;
        let mut state = self
            .gate
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        state.running = state.running.saturating_sub(1);
        state.admitted = state.admitted.saturating_sub(1);
        self.gate.cond.notify_all();
    }
}

impl Drop for HeavyReservation<'_> {
    fn drop(&mut self) {
        if !self.finished {
            self.finished = true;
            let mut state = self
                .gate
                .state
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            state.pending.remove(&self.ticket);
            state.admitted = state.admitted.saturating_sub(1);
            self.gate.cond.notify_all();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;

    #[test]
    fn reserve_rejects_immediately_beyond_limit_plus_queue() {
        let gate = HeavyGate::new(1, 1);
        let _first = gate.try_reserve().unwrap();
        let _second = gate.try_reserve().unwrap();
        // 실행 1 + 대기 1을 넘으면 즉시 거부한다.
        let err = gate.try_reserve().err().unwrap();
        assert!(err.starts_with("SESSION_BUSY:"), "{err}");
        // 예약을 버리면 다시 예약할 수 있다.
        drop(_second);
        assert!(gate.try_reserve().is_ok());
    }

    #[test]
    fn run_never_exceeds_limit_and_releases() {
        let gate = Arc::new(HeavyGate::new(2, 8));
        let running = Arc::new(AtomicUsize::new(0));
        let peak = Arc::new(AtomicUsize::new(0));
        std::thread::scope(|scope| {
            for _ in 0..8 {
                let reservation = gate.try_reserve().unwrap();
                let running = Arc::clone(&running);
                let peak = Arc::clone(&peak);
                scope.spawn(move || {
                    reservation
                        .run(|| {
                            let now = running.fetch_add(1, Ordering::SeqCst) + 1;
                            peak.fetch_max(now, Ordering::SeqCst);
                            std::thread::sleep(std::time::Duration::from_millis(20));
                            running.fetch_sub(1, Ordering::SeqCst);
                        })
                        .unwrap();
                });
            }
        });
        assert!(peak.load(Ordering::SeqCst) <= 2, "동시 실행 상한 초과");
        // 전부 끝나면 예약이 모두 반납돼 다시 상한까지 예약된다.
        let mut held = Vec::new();
        for _ in 0..10 {
            held.push(gate.try_reserve().unwrap());
        }
        assert!(gate.try_reserve().is_err());
    }

    #[test]
    fn wait_timeout_releases_reservation_without_running() {
        let gate = HeavyGate::new(1, 1).with_wait_timeout(Duration::from_millis(30));
        std::thread::scope(|scope| {
            let first = gate.try_reserve().unwrap();
            scope.spawn(move || {
                first
                    .run(|| std::thread::sleep(Duration::from_millis(200)))
                    .unwrap();
            });
            // 첫 작업이 실행 permit을 잡을 때까지 기다린다.
            std::thread::sleep(Duration::from_millis(30));
            let second = gate.try_reserve().unwrap();
            let ran = std::sync::atomic::AtomicBool::new(false);
            let err = second
                .run(|| ran.store(true, Ordering::SeqCst))
                .err()
                .unwrap();
            assert!(err.starts_with("SESSION_BUSY:"), "{err}");
            assert!(!ran.load(Ordering::SeqCst), "시간 초과 작업 실행 금지");
            // 시간 초과로 반납된 자리에는 다시 예약할 수 있다.
            assert!(gate.try_reserve().is_ok());
        });
    }

    #[test]
    fn fifo_fairness_and_reserve_time_deadline_su6() {
        // SU6 공정성: 먼저 예약한 작업이 늦게 run을 불러도 먼저
        // 실행된다(추월 금지).
        let gate = Arc::new(HeavyGate::new(1, 4));
        let holder = gate.try_reserve().unwrap();
        let second = gate.try_reserve().unwrap();
        let third = gate.try_reserve().unwrap();
        let order = Arc::new(std::sync::Mutex::new(Vec::new()));
        std::thread::scope(|scope| {
            let order3 = Arc::clone(&order);
            // 늦은 예약(third)이 먼저 run에 들어가 기다린다.
            let t3 = scope.spawn(move || {
                third
                    .run(|| order3.lock().unwrap().push(3))
                    .unwrap();
            });
            std::thread::sleep(Duration::from_millis(30));
            let order2 = Arc::clone(&order);
            let t2 = scope.spawn(move || {
                second
                    .run(|| order2.lock().unwrap().push(2))
                    .unwrap();
            });
            std::thread::sleep(Duration::from_millis(30));
            holder.run(|| {}).unwrap();
            t2.join().unwrap();
            t3.join().unwrap();
        });
        assert_eq!(*order.lock().unwrap(), vec![2, 3], "예약 순서 실행");
        // SU6 마감 기점: 예약 뒤 오래 지나 run을 부르면 대기
        // 상한을 이미 넘긴 것으로 거부한다.
        let gate = HeavyGate::new(1, 1).with_wait_timeout(Duration::from_millis(30));
        let first = gate.try_reserve().unwrap();
        let second = gate.try_reserve().unwrap();
        std::thread::scope(|scope| {
            scope.spawn(move || {
                first
                    .run(|| std::thread::sleep(Duration::from_millis(120)))
                    .unwrap();
            });
            std::thread::sleep(Duration::from_millis(60));
            let err = second.run(|| 1).err().unwrap();
            assert!(err.starts_with("SESSION_BUSY:"), "{err}");
        });
    }

    #[test]
    fn closing_recheck_blocks_queued_work_and_send_code_is_kept() {
        let gate = HeavyGate::with_error(1, 1, "STREAM_LIMIT", "전송 상한");
        let err = gate
            .try_reserve()
            .unwrap()
            .run_checked(|| false, || 1)
            .err()
            .unwrap();
        assert!(err.starts_with("STREAM_LIMIT:"), "{err}");
        // 실행 직전 거부 뒤에도 예약이 반납돼 다시 쓸 수 있다.
        assert_eq!(gate.try_reserve().unwrap().run(|| 7).unwrap(), 7);
        let _held = gate.try_reserve().unwrap();
        let _queued = gate.try_reserve().unwrap();
        let err = gate.try_reserve().err().unwrap();
        assert!(err.starts_with("STREAM_LIMIT:"), "{err}");
    }
}
