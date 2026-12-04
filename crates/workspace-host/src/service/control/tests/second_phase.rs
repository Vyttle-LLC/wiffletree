//! What a command starts and the host finishes by itself: it is the host's from then on, and
//! nothing taken from the device that gave it stops it.
use super::*;
use crate::publish;

type Meanwhile = (&'static str, bool, fn(&mut Rig, &Phone));
/// What is done to the device between the two phases, and whether the switch is on before.
fn meanwhile() -> [Meanwhile; 3] {
    [
        ("Remove", true, |rig, phone| {
            let remove = json!({"type": "remove_device", "device_id": phone.id()});
            rig.host(remove).unwrap();
        }),
        ("View only", true, |rig, phone| {
            let set = json!({"type": "set_device_level", "device_id": phone.id(),
                             "level": "view_only"});
            rig.host(set).unwrap();
        }),
        ("the switch going on", false, |rig, _| drop(rig.require())),
    ]
}

/// A project with a ticket to publish, whose Git and `gh` reach nothing.
fn rig(required: bool) -> (publish::tests::Fixture, Rig, Phone, Receiver) {
    let mut fixture = publish::tests::fixture();
    let spare = tempfile::tempdir().unwrap();
    let host = std::mem::replace(&mut fixture.host, Host::open(spare.path()).unwrap());
    let mut rig = Rig::over(host, spare);
    let (sender, events) = async_channel::bounded(64);
    rig.actor.sender = sender;
    rig.actor.publish_tools = publish::Tools {
        gh: Arc::new(|_, _| bail!("no test reaches GitHub")),
        git: Arc::new(|path, args| match publish::subcommand(args) {
            "push" | "clone" | "fetch" | "ls-remote" => bail!("no test reaches GitHub"),
            _ => crate::runtime::git_answer(path, args),
        }),
    };
    if required {
        rig.require();
    }
    let phone = Phone::enrolled(&mut rig, 1);
    if required {
        phone.check(&mut rig, &phone.line.clone());
    }
    (fixture, rig, phone, events)
}
type Receiver = async_channel::Receiver<Event>;
type Answer = async_channel::Receiver<std::result::Result<Value, String>>;

fn give(rig: &mut Rig, phone: &Phone, json: Value) -> Answer {
    let (reply, answer) = async_channel::bounded(1);
    rig.actor.process(Event::Remote(ToActor::Command {
        connection: phone.line.clone(),
        command: command(json),
        reply,
        sent: async_channel::bounded(1).1,
        code: RefusalCode::default(),
    }));
    answer
}
/// The next event that is wanted, with whatever comes before it handled.
fn next(rig: &mut Rig, events: &Receiver, wanted: fn(&Event) -> bool) -> Event {
    loop {
        let event = events.recv_blocking().unwrap();
        if wanted(&event) {
            return event;
        }
        rig.actor.process(event);
    }
}

#[test]
fn a_ticket_being_created_is_created_whatever_is_taken_from_its_device() {
    for (what, required, taken) in meanwhile() {
        let (fixture, mut rig, phone, events) = rig(required);
        let repository = rig
            .actor
            .host
            .ticket(&fixture.ticket)
            .unwrap()
            .repository_id;
        let create = json!({"type": "create_ticket", "coordinator_id": fixture.coordinator.id,
                            "repository_id": repository, "title": "Another", "brief": "Do"});
        let answer = give(&mut rig, &phone, create);
        let inspected = next(&mut rig, &events, |event| {
            matches!(event, Event::CreationInspected(..))
        });
        assert!(answer.is_empty(), "{what}: it has begun");
        taken(&mut rig, &phone);
        rig.actor.process(inspected);
        let completed = next(&mut rig, &events, |event| {
            matches!(event, Event::CreationCompleted(..))
        });
        rig.actor.process(completed);
        let answer = answer.try_recv().unwrap();
        assert!(answer.is_ok(), "{what}: {answer:?}");
        let tickets = rig.actor.host.tickets().unwrap();
        assert!(tickets.iter().any(|it| it.title == "Another"), "{what}");
    }
}

/// Held back first, so that the checkout's end gives the approval and then inspects.
#[test]
fn a_publish_approved_goes_on_whatever_is_taken_from_its_device() {
    for (what, required, taken) in meanwhile() {
        let (mut fixture, mut rig, phone, events) = rig(required);
        let caller = fixture.implementer.id.clone();
        std::mem::swap(&mut fixture.host, &mut rig.actor.host);
        let (asked, _) = fixture.publish(&caller).unwrap();
        std::mem::swap(&mut fixture.host, &mut rig.actor.host);
        assert_eq!(asked["status"], "waiting_for_human", "{what}");
        let waiting = |rig: &Rig| {
            let ticket = rig.actor.host.ticket(&fixture.ticket).unwrap();
            ticket.publishing.and_then(|request| request.waiting)
        };
        let item = waiting(&rig).unwrap();
        let reservations = &mut rig.actor.host.checkout_reservations;
        assert!(reservations.acquire(&fixture.ticket));
        let approve = json!({"type": "resolve_attention", "id": item, "answer": "approved"});
        let answer = give(&mut rig, &phone, approve);
        assert_eq!(rig.actor.checkout_deferred.len(), 1, "{what}: held back");
        rig.actor
            .host
            .checkout_reservations
            .release(&fixture.ticket);
        rig.actor.resume_checkout_commands();
        let answer = answer.try_recv().unwrap();
        assert!(answer.is_ok(), "{what}: {answer:?}");
        let checked = next(&mut rig, &events, |event| {
            matches!(event, Event::PublicationChecked(..))
        });
        taken(&mut rig, &phone);
        rig.actor.process(checked);
        assert_eq!(waiting(&rig), None, "{what}: the push began");
        next(&mut rig, &events, |event| {
            matches!(event, Event::Published(..))
        });
    }
}
