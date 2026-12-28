import '../../core/format/formatters.dart';
import '../../core/models/server_enums.g.dart';
import '../../core/ui/ds/ds.dart';
import 'services_api.dart';

/// The words and the tone of the delivery of the events to a service.
extension ServiceDeliveryTexts on ServiceDelivery {
  /// «Доходять», «Чекає повтору».
  String get stateLabel => state?.label ?? '';

  /// [stateLabel] with the time of the next attempt: «Чекає повтору:
  /// 15.03.2026 10:20».
  String get label {
    final at = nextAttemptAt;
    if (state != ServiceDeliveryState.retrying || at == null) return stateLabel;

    return '$stateLabel: ${Fmt.dateTime(at)}';
  }

  StatusTone get tone => switch (state) {
    ServiceDeliveryState.sending => StatusTone.success,
    ServiceDeliveryState.retrying => StatusTone.warning,
    ServiceDeliveryState.stopped => StatusTone.error,
    ServiceDeliveryState.pull => StatusTone.info,
    ServiceDeliveryState.off ||
    ServiceDeliveryState.idle ||
    null => StatusTone.neutral,
  };

  /// «Скільки подій чекає»; empty when there is nothing to count.
  String get waitingText => switch (waiting) {
    final n? => '$n',
    null when resync => 'перечитає все',
    null => '',
  };
}

/// What the state of the delivery of [service] means and what to do about it.
String deliveryExplanation(
  ServiceInfo service, {
  required int keepDays,
}) => switch (service.delivery.state) {
  ServiceDeliveryState.off =>
    'Сервіс вимкнено: ключ доступу не діє, події не надсилаються. Значення, '
        'які він записав у документи, лишилися там.',
  ServiceDeliveryState.idle =>
    'Адреси для повідомлень немає, і сервіс ще жодного разу не питав про '
        'події сам. Дані бази він читає своїм ключем доступу.',
  ServiceDeliveryState.pull =>
    'Адреси для повідомлень немає: сервіс сам питає програму, що змінилося.',
  ServiceDeliveryState.sending =>
    'Програма надсилає події на адресу сервісу, щойно щось змінилося.',
  ServiceDeliveryState.retrying =>
    'Остання спроба не вдалася. Програма пробує знову сама, щоразу з довшою '
        'паузою; після трьох діб невдач спроби зупиняються. Полагодили '
        'сервіс — натисніть «Спробувати знову».',
  ServiceDeliveryState.stopped =>
    'Три доби поспіль сервіс не приймав подій, тож спроби зупинено. Полагодьте '
        'сервіс або змініть адресу й натисніть «Спробувати знову». Програма '
        'береже події $keepDays днів; якщо минуло більше, сервіс дістане '
        'вказівку перечитати все.',
  null => '',
};

/// What happens when the service is switched off and on again.
String switchingOffText(String name, {required int keepDays}) =>
    'Сервіс «$name» одразу втратить доступ: ключ не діятиме, події не '
    'надсилатимуться. Поля, які він заповнив у документах, лишаться й будуть '
    'видні. Коли увімкнете знову, діятиме той самий ключ і надійдуть пропущені '
    'події; якщо мине понад $keepDays днів, сервіс дістане вказівку перечитати '
    'все.';
