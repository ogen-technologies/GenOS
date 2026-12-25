use gen_system::{Error, account::*};
#[derive(Default)]
struct Server {
    registrations: usize,
    codes: usize,
    used: bool,
    operations: Vec<[u8; 32]>,
    lost_ack: bool,
}
impl Gateway for Server {
    fn register(
        &mut self,
        _: &str,
        _: &DeviceIdentity,
        op: [u8; 32],
    ) -> Result<VerifiedAccount, Error> {
        self.registrations += 1;
        self.operations.push(op);
        if self.lost_ack {
            self.lost_ack = false;
            return Err(Error::Unavailable);
        }
        if self.used {
            return Err(Error::Denied);
        }
        self.used = true;
        Ok(VerifiedAccount {
            id: AccountId([1; 32]),
        })
    }
    fn request_code(&mut self, _: &str) -> Result<LoginChallenge, Error> {
        self.codes += 1;
        Ok(LoginChallenge {
            id: [4; 32],
            expires_in: 60,
        })
    }
    fn verify_code(
        &mut self,
        c: &LoginChallenge,
        code: &mut [u8],
    ) -> Result<VerifiedAccount, Error> {
        assert_eq!(c.id, [4; 32]);
        if code == b"123456" {
            Ok(VerifiedAccount {
                id: AccountId([1; 32]),
            })
        } else {
            Err(Error::Denied)
        }
    }
}
fn call(
    f: &mut Flow,
    s: &mut Server,
    intent: Intent,
    device: Option<&DeviceIdentity>,
    code: &mut [u8],
    now: u64,
    op: u8,
) -> Result<Option<VerifiedAccount>, Status> {
    f.execute(
        s,
        Request {
            intent,
            address: "alice@ogen-technologies.com",
            code,
            device,
            operation: [op; 32],
            now,
        },
    )
}
#[test]
fn registration_needs_hardware_is_direct_and_retries_with_same_operation() {
    let mut s = Server {
        lost_ack: true,
        ..Default::default()
    };
    let mut f = Flow::default();
    let mut device = DeviceIdentity {
        id: [9; 32],
        strength: IdentityStrength::Development,
    };
    assert!(matches!(
        call(
            &mut f,
            &mut s,
            Intent::Register,
            Some(&device),
            &mut [],
            0,
            1
        ),
        Err(Status::DeviceUnsupported)
    ));
    assert_eq!(s.registrations, 0);
    device.strength = IdentityStrength::Hardware;
    assert!(
        call(
            &mut f,
            &mut s,
            Intent::Register,
            Some(&device),
            &mut [],
            1,
            2
        )
        .is_err()
    );
    assert!(
        call(
            &mut f,
            &mut s,
            Intent::Register,
            Some(&device),
            &mut [],
            2,
            3
        )
        .unwrap()
        .is_some()
    );
    assert_eq!(s.operations, [[2; 32], [2; 32]]);
    assert_eq!(s.codes, 0);
    assert!(matches!(
        call(
            &mut f,
            &mut s,
            Intent::Register,
            Some(&device),
            &mut [],
            3,
            4
        ),
        Err(Status::RegistrationUsed)
    ));
}
#[test]
fn email_codes_expire_are_consumed_once_and_erased_on_all_paths() {
    let mut s = Server::default();
    let mut f = Flow::default();
    call(&mut f, &mut s, Intent::RequestCode, None, &mut [], 0, 0).unwrap();
    let mut code = *b"123456";
    assert!(matches!(
        call(&mut f, &mut s, Intent::VerifyCode, None, &mut code, 60, 0),
        Err(Status::Expired)
    ));
    assert_eq!(code, [0; 6]);
    call(&mut f, &mut s, Intent::RequestCode, None, &mut [], 100, 0).unwrap();
    code = *b"123456";
    assert!(
        call(&mut f, &mut s, Intent::VerifyCode, None, &mut code, 101, 0)
            .unwrap()
            .is_some()
    );
    assert_eq!(code, [0; 6]);
    code = *b"123456";
    assert!(matches!(
        call(&mut f, &mut s, Intent::VerifyCode, None, &mut code, 102, 0),
        Err(Status::Expired)
    ));
    assert_eq!(code, [0; 6]);
    call(&mut f, &mut s, Intent::RequestCode, None, &mut [], 200, 0).unwrap();
    f.cancel();
    assert!(matches!(
        call(&mut f, &mut s, Intent::VerifyCode, None, &mut code, 201, 0),
        Err(Status::Expired)
    ));
}
#[test]
fn malformed_code_can_be_edited_but_clock_rollback_invalidates_the_challenge() {
    let mut s = Server::default();
    let mut f = Flow::default();
    call(&mut f, &mut s, Intent::RequestCode, None, &mut [], 10, 0).unwrap();
    let mut bad = *b"12x";
    assert!(matches!(
        call(&mut f, &mut s, Intent::VerifyCode, None, &mut bad, 11, 0),
        Err(Status::Invalid)
    ));
    assert_eq!(bad, [0; 3]);
    let mut valid = *b"123456";
    assert!(
        call(&mut f, &mut s, Intent::VerifyCode, None, &mut valid, 12, 0)
            .unwrap()
            .is_some()
    );
    call(&mut f, &mut s, Intent::RequestCode, None, &mut [], 20, 0).unwrap();
    valid = *b"123456";
    assert!(matches!(
        call(&mut f, &mut s, Intent::VerifyCode, None, &mut valid, 19, 0),
        Err(Status::Expired)
    ));
    assert_eq!(valid, [0; 6]);
}
#[test]
fn registration_idempotency_is_bound_to_the_requested_address_and_device() {
    let mut s = Server {
        lost_ack: true,
        ..Default::default()
    };
    let mut f = Flow::default();
    let device = DeviceIdentity {
        id: [9; 32],
        strength: IdentityStrength::Hardware,
    };
    assert!(
        call(
            &mut f,
            &mut s,
            Intent::Register,
            Some(&device),
            &mut [],
            1,
            1
        )
        .is_err()
    );
    assert!(
        f.execute(
            &mut s,
            Request {
                intent: Intent::Register,
                address: "bob@ogen-technologies.com",
                device: Some(&device),
                code: &mut [],
                operation: [2; 32],
                now: 2
            }
        )
        .unwrap()
        .is_some()
    );
    assert_eq!(s.operations, [[1; 32], [2; 32]]);
}
